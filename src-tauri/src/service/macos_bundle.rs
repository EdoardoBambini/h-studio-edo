//! Preserve the signed application envelope when staging a packaged provider.
//! No publisher signature is recreated or modified. Only bounded, inspected
//! bundle files and relative links contained inside that bundle are copied.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const DIRECTORY: &str = "hStudio.app";
const MAX_NODES: usize = 8192;
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Node {
    Directory,
    File { sha256: String },
    Link { target: String },
}
#[derive(Clone)]
pub(super) struct Snapshot {
    root: PathBuf,
    nodes: BTreeMap<String, Node>,
}
fn relative(name: &str) -> Result<&Path, String> {
    let path = Path::new(name);
    if name.is_empty()
        || name.len() > 2048
        || !path
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
        || path.extension().is_some_and(|extension| {
            ["gguf", "safetensors", "pt", "pth", "onnx", "pkl"]
                .iter()
                .any(|model| extension.eq_ignore_ascii_case(model))
        })
    {
        return Err("The application bundle contains an unsupported path or model file".into());
    }
    Ok(path)
}
fn inventory(root: &Path, owned: bool) -> Result<BTreeMap<String, Node>, String> {
    let mut nodes = BTreeMap::new();
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .max_depth(32)
    {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.path() == root {
            continue;
        }
        let name = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("Invalid application bundle path")?
            .to_owned();
        relative(&name)?;
        if nodes.len() >= MAX_NODES {
            return Err("The application bundle contains too many files".into());
        }
        let metadata = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if owned && metadata.uid() != uid() {
            return Err("The staged application must belong to your account".into());
        }
        let node = if metadata.file_type().is_symlink() {
            let target = fs::read_link(entry.path()).map_err(|e| e.to_string())?;
            if target.is_absolute()
                || !fs::canonicalize(entry.path())
                    .map_err(|e| e.to_string())?
                    .starts_with(root)
            {
                return Err("Application bundle links must stay inside the bundle".into());
            }
            Node::Link {
                target: target
                    .to_str()
                    .ok_or("Invalid application bundle link")?
                    .to_owned(),
            }
        } else if metadata.is_dir() {
            if entry.depth() == 32
                && fs::read_dir(entry.path())
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_some()
            {
                return Err("The application bundle is nested too deeply".into());
            }
            Node::Directory
        } else if metadata.is_file() {
            total = total
                .checked_add(metadata.len())
                .ok_or("The application bundle is too large")?;
            if total > MAX_BYTES {
                return Err("The application bundle exceeds its 4 GiB staging limit".into());
            }
            Node::File {
                sha256: runtime_file_hash(entry.path(), MAX_BYTES)?,
            }
        } else {
            return Err("The application bundle contains a special file".into());
        };
        nodes.insert(name, node);
    }
    if !nodes.contains_key("Contents/Info.plist") || !nodes.contains_key("Contents/MacOS/h-studio")
    {
        return Err("The application bundle is missing its executable or Info.plist".into());
    }
    Ok(nodes)
}
pub(super) fn verify(root: &Path) -> Result<(), String> {
    let mut child = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot verify the application's macOS signature: {e}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Cannot inspect the application's macOS signature")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let message = reader.join().unwrap_or_default();
                if status.success() {
                    return Ok(());
                }
                return Err(format!("The application's macOS signature is invalid. Install an unmodified copy of hStudio before setting up its provider. {}", message.trim().chars().take(1000).collect::<String>()));
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(e) => format!("Cannot verify the application's macOS signature: {e}"),
                    _ => "Verifying the application's macOS signature timed out".into(),
                });
            }
        }
    }
}
pub(super) fn inspect(executable: &Path) -> Result<Option<Snapshot>, String> {
    let Some(macos) = executable
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "MacOS"))
    else {
        return Ok(None);
    };
    let Some(contents) = macos
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "Contents"))
    else {
        return Ok(None);
    };
    let Some(root) = contents
        .parent()
        .filter(|p| p.extension().is_some_and(|n| n.eq_ignore_ascii_case("app")))
    else {
        return Ok(None);
    };
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    verify(&root)?;
    let nodes = inventory(&root, false)?;
    Ok(Some(Snapshot { root, nodes }))
}
impl Snapshot {
    pub(super) fn stamp(&self) -> Value {
        json!({"directory":DIRECTORY,"nodes":self.nodes})
    }
    pub(super) fn copy(&self, generation: &Path) -> Result<(), String> {
        let destination = generation.join(DIRECTORY);
        fs::create_dir(&destination).map_err(|e| e.to_string())?;
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        for (name, node) in &self.nodes {
            let relative = relative(name)?;
            let source = self.root.join(relative);
            let target = destination.join(relative);
            match node {
                Node::Directory => {
                    fs::create_dir(&target).map_err(|e| e.to_string())?;
                    fs::set_permissions(&target, fs::Permissions::from_mode(0o700))
                        .map_err(|e| e.to_string())?;
                }
                Node::File { sha256 } => {
                    let executable =
                        fs::metadata(&source).map_err(|e| e.to_string())?.mode() & 0o111 != 0;
                    copy_runtime_file(&source, &target, Some(sha256), executable)?;
                }
                Node::Link { target: value } => {
                    std::os::unix::fs::symlink(value, &target).map_err(|e| e.to_string())?;
                }
            }
        }
        if inventory(&destination, true)? != self.nodes {
            return Err("The application bundle changed during provider setup".into());
        }
        verify(&destination)?;
        std::os::unix::fs::symlink(
            format!("{DIRECTORY}/Contents/MacOS/h-studio"),
            generation.join("h-studio"),
        )
        .map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(
            format!("{DIRECTORY}/Contents/Resources"),
            generation.join("resources"),
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
fn aliases_match(root: &Path) -> bool {
    [
        ("h-studio", format!("{DIRECTORY}/Contents/MacOS/h-studio")),
        ("resources", format!("{DIRECTORY}/Contents/Resources")),
    ]
    .iter()
    .all(|(name, target)| {
        let path = root.join(name);
        fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink() && m.uid() == uid())
            && fs::read_link(path).is_ok_and(|p| p == Path::new(target))
    })
}
fn recorded(stamp: &Value) -> Option<BTreeMap<String, Node>> {
    let value = stamp.get("appBundle")?;
    if value["directory"] != DIRECTORY {
        return None;
    }
    let nodes: BTreeMap<String, Node> = serde_json::from_value(value["nodes"].clone()).ok()?;
    if nodes.is_empty()
        || nodes.len() > MAX_NODES
        || nodes.keys().any(|name| relative(name).is_err())
    {
        return None;
    }
    Some(nodes)
}
pub(super) fn matches(root: &Path, stamp: &Value) -> bool {
    let Some(expected) = recorded(stamp) else {
        return false;
    };
    aliases_match(root)
        && inventory(&root.join(DIRECTORY), true).is_ok_and(|nodes| nodes == expected)
        && verify(&root.join(DIRECTORY)).is_ok()
}
pub(super) fn managed(root: &Path, stamp: &Value) -> bool {
    if !matches(root, stamp) {
        return false;
    }
    fs::read_dir(root).is_ok_and(|entries| {
        entries.into_iter().all(|entry| {
            entry.is_ok_and(|entry| {
                matches!(
                    entry.file_name().to_str(),
                    Some("h-studio" | "resources" | "source-stamp.json" | DIRECTORY)
                )
            })
        })
    })
}
pub(super) fn cleanup(root: &Path, stamp: &Value) -> Result<bool, String> {
    let Some(nodes) = recorded(stamp) else {
        return Ok(false);
    };
    let bundle = root.join(DIRECTORY);
    if !fs::symlink_metadata(&bundle)
        .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink() && m.uid() == uid())
    {
        return Ok(true);
    }
    let mut directories = vec![];
    for (name, node) in nodes {
        let path = bundle.join(relative(&name)?);
        if path
            .ancestors()
            .skip(1)
            .take_while(|p| *p != bundle)
            .any(|parent| {
                !fs::symlink_metadata(parent)
                    .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink() && m.uid() == uid())
            })
        {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.uid() != uid() {
            continue;
        }
        match node {
            Node::File { sha256 }
                if metadata.is_file()
                    && !metadata.file_type().is_symlink()
                    && verified_staged_file(&path, &sha256, MAX_BYTES) =>
            {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Node::Link { target }
                if metadata.file_type().is_symlink()
                    && fs::read_link(&path).is_ok_and(|p| p == Path::new(&target)) =>
            {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Node::Directory if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                directories.push(path)
            }
            _ => {}
        }
    }
    directories.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for directory in directories {
        let _ = fs::remove_dir(directory);
    }
    let _ = fs::remove_dir(&bundle);
    if aliases_match(root) {
        for name in ["h-studio", "resources"] {
            fs::remove_file(root.join(name)).map_err(|e| e.to_string())?;
        }
    }
    Ok(true)
}
