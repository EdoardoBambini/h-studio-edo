//! Reviewed, app-private installation recipes. No shell commands or system installs.
use crate::integrations::IntegrationInput;
use futures_util::StreamExt;
use process_wrap::tokio::{CommandWrap, KillOnDrop};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

static NODE_INSTALL_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[cfg(unix)]
struct InstallerGroup(i32);
#[cfg(unix)]
impl Drop for InstallerGroup {
    fn drop(&mut self) {
        if self.0 > 0 {
            unsafe {
                libc::kill(-self.0, libc::SIGKILL);
            }
        }
    }
}
const NODE_VERSION: &str = "22.23.4";
const REA_VERSION: &str = "6.5.0";

fn recipe() -> Result<(&'static str, &'static str), String> {
    match (std::env::consts::OS,std::env::consts::ARCH) {
        ("macos","aarch64")=>Ok(("darwin-arm64.tar.gz","c9e1dbc748b33ed2d14f42445191ecaf14c56259c7a9a26d0042c49ec2b66428")),
        ("linux","x86_64")=>Ok(("linux-x64.tar.gz","b8492284c76a54baf58d61668dd0e41ee0fc98adabf9503d30f05d08f55b4406")),
        ("windows","x86_64")=>Ok(("win-x64.zip","cbc74b5e0982c9dbb41525fd8fb5dcd32fbee237863f7829072f4639a1ce5f20")),
        _=>Err("Managed MCP installation is unavailable on this architecture; add an existing local server instead".into()),
    }
}
fn paths(root: &Path) -> (PathBuf, PathBuf) {
    if cfg!(windows) {
        (
            root.join("node.exe"),
            root.join("node_modules/npm/bin/npm-cli.js"),
        )
    } else {
        (
            root.join("bin/node"),
            root.join("lib/node_modules/npm/bin/npm-cli.js"),
        )
    }
}
fn ensure_tree(path: &Path) -> Result<(), String> {
    if path.exists()
        && fs::symlink_metadata(path)
            .map_err(|_| "Cannot inspect integration runtime")?
            .file_type()
            .is_symlink()
    {
        return Err("Integration runtime directory must not be a symbolic link".into());
    }
    fs::create_dir_all(path).map_err(|_| "Cannot create integration runtime directory".into())
}
fn extract_node(bytes: &[u8], stage: &Path, zip: bool) -> Result<(), String> {
    let relative = |path: &Path| -> Result<PathBuf, String> {
        let mut components = path.components();
        let Some(std::path::Component::Normal(_)) = components.next() else {
            return Err("Invalid runtime archive path".into());
        };
        let mut result = PathBuf::new();
        for c in components {
            match c {
                std::path::Component::Normal(part) => result.push(part),
                _ => return Err("Runtime archive contains an unsafe path".into()),
            }
        }
        Ok(result)
    };
    let mut expanded = 0u64;
    let mut files = 0usize;
    if zip {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|_| "Invalid Node.js runtime archive")?;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|_| "Cannot read runtime archive")?;
            let path = file.enclosed_name().ok_or("Unsafe runtime archive path")?;
            let part = relative(&path)?;
            if part.as_os_str().is_empty() {
                continue;
            }
            if file
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                continue;
            }
            expanded = expanded
                .checked_add(file.size())
                .ok_or("Runtime archive exceeds its limit")?;
            files += 1;
            if expanded > 250 * 1024 * 1024 || files > 15000 {
                return Err("Runtime archive exceeds its limit".into());
            }
            let out = stage.join(part);
            if file.is_dir() {
                ensure_tree(&out)?;
            } else {
                ensure_tree(out.parent().ok_or("Invalid archive path")?)?;
                let mut dest = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&out)
                    .map_err(|_| "Cannot extract runtime file")?;
                std::io::copy(&mut file, &mut dest).map_err(|_| "Cannot extract runtime file")?;
            }
        }
    } else {
        let reader = flate2::read::GzDecoder::new(bytes);
        let mut archive = tar::Archive::new(reader);
        for entry in archive
            .entries()
            .map_err(|_| "Cannot read Node.js runtime archive")?
        {
            let mut file = entry.map_err(|_| "Invalid runtime archive entry")?;
            let part = relative(&file.path().map_err(|_| "Invalid runtime archive path")?)?;
            if part.as_os_str().is_empty() {
                continue;
            }
            let kind = file.header().entry_type();
            if !kind.is_file() && !kind.is_dir() {
                continue;
            }
            expanded = expanded
                .checked_add(file.size())
                .ok_or("Runtime archive exceeds its limit")?;
            files += 1;
            if expanded > 250 * 1024 * 1024 || files > 15000 {
                return Err("Runtime archive exceeds its limit".into());
            }
            let out = stage.join(part);
            if kind.is_dir() {
                ensure_tree(&out)?;
            } else {
                ensure_tree(out.parent().ok_or("Invalid archive path")?)?;
                let mut options = fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(if file.header().mode().unwrap_or(0) & 0o111 != 0 {
                        0o700
                    } else {
                        0o600
                    });
                }
                let mut dest = options
                    .open(&out)
                    .map_err(|_| "Cannot extract runtime file")?;
                std::io::copy(&mut file, &mut dest).map_err(|_| "Cannot extract runtime file")?;
            }
        }
    }
    Ok(())
}
async fn node_runtime(base: &Path) -> Result<PathBuf, String> {
    let _install = NODE_INSTALL_GATE.lock().await;
    let root = base.join(format!("node-{NODE_VERSION}"));
    let (node, npm) = paths(&root);
    let marker = root.join("hstudio-runtime.json");
    if let (Ok(data), true, true) = (fs::read(&marker), node.is_file(), npm.is_file()) {
        let saved: serde_json::Value = serde_json::from_slice(&data)
            .map_err(|_| "Integration runtime inventory is invalid")?;
        let bytes = fs::read(&node).map_err(|_| "Cannot inspect integration runtime")?;
        if saved["version"] == NODE_VERSION
            && saved["sha256"] == format!("{:x}", Sha256::digest(bytes))
        {
            return Ok(root);
        }
        return Err(
            "Integration runtime integrity check failed; remove this connection and retry setup"
                .into(),
        );
    }
    let (platform, expected) = recipe()?;
    let url = format!("https://nodejs.org/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-{platform}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(80))
        .build()
        .map_err(|_| "Cannot initialize runtime download")?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "Cannot download the private Node.js runtime; check your connection")?;
    if !response.status().is_success() {
        return Err("Node.js runtime download was not accepted".into());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = vec![];
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "Runtime download was interrupted")?;
        if bytes.len() + chunk.len() > 80 * 1024 * 1024 {
            return Err("Runtime download exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err("Node.js runtime checksum does not match the pinned release".into());
    }
    let stage = base.join(format!("node-stage-{}", uuid::Uuid::new_v4()));
    crate::agent_providers::private_directory(&stage)?;
    let result = (|| {
        extract_node(&bytes, &stage, platform.ends_with(".zip"))?;
        let (node, npm) = paths(&stage);
        if !node.is_file() || !npm.is_file() {
            return Err("Node.js runtime is incomplete".into());
        }
        let digest = format!(
            "{:x}",
            Sha256::digest(fs::read(&node).map_err(|_| "Cannot verify integration runtime")?)
        );
        fs::write(
            stage.join("hstudio-runtime.json"),
            serde_json::json!({"version":NODE_VERSION,"sha256":digest}).to_string(),
        )
        .map_err(|_| "Cannot save runtime inventory")?;
        fs::rename(&stage, &root).map_err(|_| "Cannot commit integration runtime")?;
        Ok(root)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

pub(crate) async fn install_rea(data_dir: &Path) -> Result<IntegrationInput, String> {
    let base = data_dir.join("integrations/managed");
    crate::agent_providers::private_directory(&base)?;
    let runtime = node_runtime(&base).await?;
    let (node, npm) = paths(&runtime);
    let package = base.join(format!("rea-{REA_VERSION}"));
    let entry = package.join("node_modules/rea-agents/scripts/rea.mjs");
    if !entry.is_file() {
        let stage = base.join(format!("rea-stage-{}", uuid::Uuid::new_v4()));
        crate::agent_providers::private_directory(&stage)?;
        let result = async {
            let mut command = tokio::process::Command::new(&node);
            command
                .arg(&npm)
                .args([
                    "install",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--omit=dev",
                    "--registry=https://registry.npmjs.org",
                    "--prefix",
                ])
                .arg(&stage)
                .arg(format!("rea-agents@{REA_VERSION}"));
            command
                .current_dir(&stage)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // Ignore project/user npm configuration and inherited credential vars.
            let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.to_path_buf());
            let path = node.parent().ok_or("Invalid Node.js runtime")?;
            command
                .env_clear()
                .env("PATH", path)
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("npm_config_cache", base.join("npm-cache"))
                .env("npm_config_userconfig", stage.join("empty.npmrc"))
                .env("npm_config_globalconfig", stage.join("empty-global.npmrc"));
            for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "TMPDIR"] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
            fs::write(stage.join("empty.npmrc"), b"")
                .map_err(|_| "Cannot isolate npm configuration")?;
            fs::write(stage.join("empty-global.npmrc"), b"")
                .map_err(|_| "Cannot isolate npm configuration")?;
            let mut wrapped = CommandWrap::from(command);
            wrapped.wrap(KillOnDrop);
            #[cfg(unix)]
            wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
            #[cfg(windows)]
            wrapped.wrap(process_wrap::tokio::JobObject);
            let mut child = wrapped
                .spawn()
                .map_err(|_| "Cannot start the private integration installer")?;
            #[cfg(unix)]
            let _group = InstallerGroup(
                child
                    .id()
                    .and_then(|id| i32::try_from(id).ok())
                    .ok_or("Cannot identify the installer process group")?,
            );
            let status = tokio::time::timeout(Duration::from_secs(70), child.wait())
                .await
                .map_err(|_| "Integration installation timed out; retry setup")?
                .map_err(|_| "Cannot wait for integration installation")?;
            if !status.success() {
                return Err("REA installation failed; check network access and retry setup".into());
            }
            if !stage
                .join("node_modules/rea-agents/scripts/rea.mjs")
                .is_file()
            {
                return Err("The installed REA package is incomplete".into());
            }
            fs::rename(&stage, &package).map_err(|_| "Cannot commit the REA installation")?;
            Ok::<(), String>(())
        }
        .await;
        if result.is_err() {
            let _ = fs::remove_dir_all(stage);
        }
        result?;
    }
    crate::integration_skills::install_bundled_rea(data_dir, &package)?;
    Ok(IntegrationInput{icon:None,id:None,catalog_id:Some("rea".into()),name:"REA".into(),description:"Inspect applications, packages and binaries. Additional engines may be required for native analysis.".into(),transport:"stdio".into(),command:node.to_string_lossy().into(),args:vec![entry.to_string_lossy().into(),"mcp".into()],cwd:Some(package.to_string_lossy().into()),url:String::new(),enabled:true,secret:None,env:Some(BTreeMap::new()),headers:None})
}

/// npx recipes from the catalog use hStudio's private runtime too. This is only
/// reached after a local command has been reviewed and saved by the user.
pub(crate) async fn prepare_command(
    config: &mut crate::integration_transport::TransportConfig,
    data_dir: &Path,
) -> Result<(), String> {
    if config.transport != "stdio"
        || !["npx", "npx.cmd", "node", "node.exe"].contains(&config.command.as_str())
    {
        return Ok(());
    }
    let use_node = ["node", "node.exe"].contains(&config.command.as_str());
    let base = data_dir.join("integrations/managed");
    crate::agent_providers::private_directory(&base)?;
    let runtime = node_runtime(&base).await?;
    let (node, npm) = paths(&runtime);
    let npx = npm
        .parent()
        .ok_or("Invalid npm runtime")?
        .join("npx-cli.js");
    if !npx.is_file() {
        return Err("Private npm runtime is incomplete".into());
    }
    let mut args = if use_node {
        Vec::new()
    } else {
        vec![npx.to_string_lossy().into_owned()]
    };
    args.extend(config.args.clone());
    config.command = node.to_string_lossy().into_owned();
    config.args = args;
    let mut paths = vec![node
        .parent()
        .ok_or("Invalid Node.js runtime")?
        .to_path_buf()];
    if let Some(current) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&current));
    }
    let path = std::env::join_paths(paths)
        .map_err(|_| "Cannot prepare integration executable search path")?;
    config
        .env
        .entry("PATH".into())
        .or_insert_with(|| path.to_string_lossy().into_owned());
    config.env.insert(
        "npm_config_cache".into(),
        base.join("npm-cache").to_string_lossy().into_owned(),
    );
    config
        .env
        .insert("npm_config_ignore_scripts".into(), "true".into());
    config.env.insert("npm_config_audit".into(), "false".into());
    config.env.insert("npm_config_fund".into(), "false".into());
    config.env.insert(
        "npm_config_registry".into(),
        "https://registry.npmjs.org".into(),
    );
    let userconfig = base.join("empty.npmrc");
    if !userconfig.exists() {
        fs::write(&userconfig, b"").map_err(|_| "Cannot prepare private npm configuration")?;
    }
    config.env.insert(
        "npm_config_userconfig".into(),
        userconfig.to_string_lossy().into_owned(),
    );
    let globalconfig = base.join("empty-global.npmrc");
    if !globalconfig.exists() {
        fs::write(&globalconfig, b"").map_err(|_| "Cannot prepare private npm configuration")?;
    }
    config.env.insert(
        "npm_config_globalconfig".into(),
        globalconfig.to_string_lossy().into_owned(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn node_recipe_is_pinned_and_matches_supported_architecture() {
        let (platform, sha) = recipe().unwrap();
        assert!(platform.ends_with(".tar.gz") || platform.ends_with(".zip"));
        assert_eq!(sha.len(), 64);
        assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    #[test]
    fn extraction_keeps_files_below_the_selected_runtime_root() {
        let root =
            std::env::temp_dir().join(format!("hstudio-mcp-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let out = Vec::new();
        let gzip = flate2::write::GzEncoder::new(out, flate2::Compression::default());
        let mut builder = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o600);
        header.set_cksum();
        builder
            .append_data(&mut header, "node-v22.23.4/bin/node", &b"x"[..])
            .unwrap();
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        extract_node(&bytes, &root, false).unwrap();
        assert_eq!(fs::read(root.join("bin/node")).unwrap(), b"x");
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Downloads pinned Node.js/REA into an isolated private fixture; requires npm registry access"]
    async fn managed_rea_installs_and_serves_real_mcp_tools() {
        let root = std::env::var_os("HSTUDIO_MANAGED_TEST_DIRECTORY")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("hstudio-managed-rea-{}", uuid::Uuid::new_v4()))
            });
        println!("Managed install fixture: {}", root.display());
        let manager = crate::integrations::Integrations::new(&root).unwrap();
        let installed = manager.install("rea").await.unwrap();
        let (_tx, mut cancel) = tokio::sync::watch::channel(false);
        let tools = manager.tools(&installed.id, &mut cancel).await.unwrap();
        assert!(tools.len() > 30);
        let public = serde_json::to_string(&manager.get(&installed.id).unwrap()).unwrap();
        assert!(public.contains("ready"));
        if tools.iter().any(|tool| tool.name == "binary_session") {
            let session = manager
                .call(
                    &installed.id,
                    "binary_session",
                    serde_json::json!({}),
                    &mut cancel,
                )
                .await
                .unwrap();
            assert!(session.is_object());
        }
        manager.clear_connections();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            root.join("agent/skills/reverse-engineer-anything/SKILL.md")
                .is_file(),
            "REA setup must install its matching skill"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
#[cfg(test)]
mod npx_live_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Downloads a pinned MCP server and private Node runtime; requires npm registry access"]
    async fn registry_npx_recipe_works_without_system_node_or_npm() {
        let root =
            std::env::temp_dir().join(format!("hstudio-private-npx-{}", uuid::Uuid::new_v4()));
        println!("Private npx fixture: {}", root.display());
        let manager = crate::integrations::Integrations::new(&root).unwrap();
        let saved = manager
            .save(IntegrationInput {
                icon: None,
                id: None,
                catalog_id: None,
                name: "Memory fixture".into(),
                description: "Private npm fixture".into(),
                transport: "stdio".into(),
                command: "npx".into(),
                args: vec![
                    "--yes".into(),
                    "@modelcontextprotocol/server-memory@2.0.1".into(),
                ],
                cwd: Some(root.to_string_lossy().into()),
                url: String::new(),
                enabled: true,
                secret: None,
                env: Some(BTreeMap::from([(
                    "MEMORY_FILE_PATH".into(),
                    root.join("fixture-memory.json").to_string_lossy().into(),
                )])),
                headers: None,
            })
            .unwrap();
        let (_tx, mut cancel) = tokio::sync::watch::channel(false);
        let tools = manager.tools(&saved.id, &mut cancel).await.unwrap();
        assert!(tools.iter().any(|tool| tool.name == "read_graph"));
        let graph = manager
            .call(&saved.id, "read_graph", serde_json::json!({}), &mut cancel)
            .await
            .unwrap();
        assert!(graph.is_object());
        manager.clear_connections();
        tokio::time::sleep(Duration::from_millis(500)).await;
        fs::remove_dir_all(root).unwrap();
    }
}
