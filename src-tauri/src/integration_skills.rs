//! Import explicitly reviewed Agent Skills packages into private app storage.
use crate::agent::{AgentManager, AgentSession};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use walkdir::WalkDir;

const MAX_SKILL_FILES: usize = 1024;
const MAX_SKILL_ENTRIES: usize = 2048;
const MAX_SKILL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SKILL_FILE_BYTES: u64 = 2 * 1024 * 1024;
static SETTINGS_GATE: Mutex<()> = Mutex::new(());
fn settings_path(data: &Path) -> PathBuf {
    data.join("agent/skill-settings.json")
}
pub(crate) fn disabled_ids(data: &Path) -> Result<HashSet<String>, String> {
    let path = settings_path(data);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(_) => return Err("Cannot inspect skill settings".into()),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 128 * 1024 {
        return Err("Invalid skill settings; the file has been retained".into());
    }
    let value: Value = serde_json::from_slice(&read_bounded(&path, 128 * 1024)?)
        .map_err(|_| "Skill settings could not be read; the file has been retained")?;
    let values = value["disabledIds"]
        .as_array()
        .ok_or("Invalid skill settings; the file has been retained")?;
    if values.len() > 1024
        || values.iter().any(|id| {
            id.as_str()
                .is_none_or(|id| id.is_empty() || id.len() > 256 || id.contains(['\0', '\r', '\n']))
        })
    {
        return Err("Invalid skill settings; the file has been retained".into());
    }
    Ok(values
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}
pub(crate) fn set_ids_enabled(data: &Path, ids: &[String], enabled: bool) -> Result<(), String> {
    let _gate = SETTINGS_GATE
        .lock()
        .map_err(|_| "Skill settings unavailable")?;
    let mut disabled = disabled_ids(data)?;
    for id in ids {
        if id.is_empty() || id.len() > 256 || id.contains(['\0', '\r', '\n']) {
            return Err("Invalid skill identity".into());
        }
        if enabled {
            disabled.remove(id);
        } else {
            disabled.insert(id.clone());
        }
    }
    if disabled.len() > 1024 {
        return Err("Skill settings contain too many disabled items".into());
    }
    let path = settings_path(data);
    crate::agent_providers::private_directory(path.parent().ok_or("Invalid skill settings path")?)?;
    let mut disabled = disabled.into_iter().collect::<Vec<_>>();
    disabled.sort();
    let bytes = serde_json::to_vec(&json!({"disabledIds":disabled}))
        .map_err(|_| "Cannot serialize skill settings")?;
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|_| "Cannot write skill settings")?;
        crate::agent_providers::protect_path(&temp, false)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Cannot save skill settings")?;
        fs::rename(&temp, path).map_err(|_| "Cannot replace skill settings".to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
pub fn set_enabled(manager: &AgentManager, id: &str, enabled: bool) -> Result<(), String> {
    if !manager
        .all_skills_for_session(&AgentSession::draft())
        .iter()
        .any(|skill| skill.id == id)
    {
        return Err("Skill no longer exists".into());
    }
    set_ids_enabled(manager.data_dir(), &[id.to_owned()], enabled)
}
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| "Cannot inspect skill file")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit {
        return Err("Skill file is invalid or exceeds its size limit".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("Skill files cannot use reparse points".into());
        }
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut bytes = vec![];
    let file = options.open(path).map_err(|_| "Cannot open skill file")?;
    let opened = file
        .metadata()
        .map_err(|_| "Cannot inspect open skill file")?;
    if !opened.is_file() || opened.len() > limit {
        return Err("Skill file is invalid or exceeds its size limit".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if opened.file_attributes() & 0x400 != 0 {
            return Err("Skill files cannot use reparse points".into());
        }
    }
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read skill file")?;
    if bytes.len() as u64 > limit {
        return Err("Skill file grew beyond its size limit".into());
    }
    Ok(bytes)
}

pub fn list(manager: &AgentManager) -> Result<Value, String> {
    let directory = manager.data_dir().join("agent/skills");
    let disabled = disabled_ids(manager.data_dir())?;
    Ok(json!(manager
        .all_skills_for_session(&AgentSession::draft())
        .into_iter()
        .map(|skill| {
            let removable = Path::new(&skill.source).canonicalize().ok()
                == directory.canonicalize().ok()
                && skill.source != "hStudio";
            let mut value = serde_json::to_value(&skill).unwrap_or(Value::Null);
            value["removable"] = json!(removable);
            value["enabled"] = json!(!disabled.contains(&skill.id));
            let presentation = skill_presentation(&skill);
            for (key, entry) in presentation.as_object().into_iter().flatten() {
                value[key] = entry.clone();
            }
            if skill.source == "hStudio" {
                let metadata = crate::system_skills::metadata(
                    &skill.name,
                    crate::agent_images::configured(manager.data_dir(), true),
                );
                for (key, entry) in metadata.as_object().into_iter().flatten() {
                    value[key] = entry.clone();
                }
            }
            value
        })
        .collect::<Vec<_>>()))
}
pub(crate) fn private_marker(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|v| v.to_str()),
        Some(".hstudio-origin.json" | ".hstudio-package.json")
    )
}
fn package_name(path: &Path) -> Result<String, String> {
    let file = path.join("SKILL.md");
    let meta =
        fs::symlink_metadata(&file).map_err(|_| "Choose a skill folder containing SKILL.md")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 64 * 1024 {
        return Err("SKILL.md must be a regular text file up to 64 KiB".into());
    }
    let body = String::from_utf8(read_bounded(&file, 64 * 1024)?)
        .map_err(|_| "SKILL.md must contain UTF-8 text")?;
    let front = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))
        .and_then(|text| text.split("\n---").next())
        .ok_or("SKILL.md needs Agent Skills frontmatter")?;
    let name = front
        .lines()
        .find_map(|line| line.strip_prefix("name:"))
        .map(|s| s.trim().trim_matches(['\'', '"']))
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or("Skill name must use up to 64 letters, numbers, hyphens or underscores")?;
    if !front.lines().any(|line| {
        line.strip_prefix("description:")
            .is_some_and(|value| !value.trim().is_empty())
    }) {
        return Err("SKILL.md needs a description for automatic discovery".into());
    }
    Ok(name.to_string())
}
pub fn review(source: &Path) -> Result<Value, String> {
    let name = package_name(source)?;
    let mut entries = WalkDir::new(source)
        .follow_links(false)
        .max_depth(12)
        .into_iter()
        .take(MAX_SKILL_ENTRIES + 2)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Cannot inspect the skill package")?;
    if entries.len() > MAX_SKILL_ENTRIES + 1 {
        return Err("Skill package contains too many files and folders".into());
    }
    entries.sort_by(|a, b| a.path().cmp(b.path()));
    let mut digest = Sha256::new();
    let mut total = 0u64;
    let mut files = Vec::new();
    for entry in entries {
        if entry.path() == source || private_marker(entry.path()) {
            continue;
        }
        if entry.file_type().is_symlink() {
            return Err("Skill packages cannot contain symbolic links".into());
        }
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err("Skill packages must contain regular files".into());
        }
        let relative = entry
            .path()
            .strip_prefix(source)
            .map_err(|_| "Invalid skill path")?;
        let size = entry
            .metadata()
            .map_err(|_| "Cannot inspect skill file")?
            .len();
        total = total
            .checked_add(size)
            .ok_or("Skill package is too large")?;
        if size > MAX_SKILL_FILE_BYTES || total > MAX_SKILL_BYTES || files.len() >= MAX_SKILL_FILES
        {
            return Err("Skill package exceeds its file or size limits".into());
        }
        let content = read_bounded(entry.path(), MAX_SKILL_FILE_BYTES)?;
        total = total - size + content.len() as u64;
        if total > MAX_SKILL_BYTES {
            return Err("Skill package grew beyond its total size limit".into());
        }
        let path = relative.to_string_lossy();
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path.as_bytes());
        digest.update((content.len() as u64).to_le_bytes());
        digest.update(&content);
        files.push(path.into_owned());
    }
    let instructions = String::from_utf8(read_bounded(&source.join("SKILL.md"), 64 * 1024)?)
        .map_err(|_| "SKILL.md must contain UTF-8 text")?;
    Ok(
        json!({"name":name,"files":files,"bytes":total,"revision":format!("{:x}",digest.finalize()),"instructions":instructions}),
    )
}
/// Only the small, documented interface fields are interpreted. YAML tags,
/// aliases and executable/plugin instructions are never evaluated.
pub(crate) fn parse_interface(bytes: &[u8]) -> Value {
    if bytes.len() > 32 * 1024 {
        return json!({});
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return json!({});
    };
    let lines = text.lines().collect::<Vec<_>>();
    let mut interface = false;
    let mut result = json!({});
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indentation = line.len() - line.trim_start_matches(' ').len();
        if indentation == 0 {
            interface = line.trim() == "interface:";
            continue;
        }
        if !interface {
            continue;
        }
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let field = match key {
            "display_name" => "displayName",
            "short_description" => "shortDescription",
            "icon_small" => "iconSmall",
            "icon_large" => "iconLarge",
            _ => continue,
        };
        let value = value.trim();
        let parsed = if matches!(value, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
            let mut parts = vec![];
            while index < lines.len() {
                let continuation = lines[index];
                let indent = continuation.len() - continuation.trim_start_matches(' ').len();
                if !continuation.trim().is_empty() && indent <= indentation {
                    break;
                }
                parts.push(continuation.trim().to_owned());
                index += 1;
            }
            parts.join(if value.starts_with('>') { " " } else { "\n" })
        } else if value.starts_with('"') {
            serde_json::from_str::<String>(value)
                .ok()
                .unwrap_or_default()
        } else if value.starts_with('\'') && value.ends_with('\'') && value.len() > 1 {
            value[1..value.len() - 1].replace("''", "'")
        } else if value.starts_with(['!', '&', '*', '{', '[']) {
            String::new()
        } else {
            value.split(" #").next().unwrap_or("").trim().to_owned()
        };
        let limit = if field == "displayName" {
            160
        } else if field == "shortDescription" {
            512
        } else {
            2048
        };
        let parsed = parsed.chars().take(limit).collect::<String>();
        if !parsed.is_empty() {
            result[field] = json!(parsed);
        }
    }
    result
}
pub(crate) fn markdown_body(body: &str) -> String {
    if let Some(front) = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))
    {
        if let Some((_, body)) = front.split_once("\n---") {
            return body.trim_start_matches(['\r', '\n']).to_owned();
        }
    }
    body.to_owned()
}
fn local_asset(root: &Path, path: &str) -> Result<PathBuf, String> {
    let path = path.strip_prefix("./").unwrap_or(path);
    if path.contains(['\\', ':', '\0'])
        || path.is_empty()
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err("Invalid skill asset path".into());
    }
    let canonical_root = root.canonicalize().map_err(|_| "Skill is unavailable")?;
    let target = canonical_root.join(path);
    let canonical = target
        .canonicalize()
        .map_err(|_| "Skill asset is unavailable")?;
    if !canonical.starts_with(&canonical_root) {
        return Err("Skill assets must remain in their package".into());
    }
    read_bounded(&target, 256 * 1024)?;
    Ok(target)
}
pub(crate) fn skill_presentation(skill: &crate::agent::AgentSkill) -> Value {
    let (mut display_name, mut short_description) = (skill.name.clone(), skill.description.clone());
    let mut icon = Value::Null;
    if skill.source == "hStudio" {
        display_name = match skill.name.as_str() {
            "create-skill" => "Create skill",
            "create-plugin" => "Create plugin",
            "install-skill" => "Install skill",
            "review-agent" => "Review agent",
            "hstudio-docs" => "hStudio documentation",
            "image-generation" => "Image generation",
            _ => &skill.name,
        }
        .into();
    } else {
        let root = Path::new(&skill.source).join(&skill.name);
        if let Ok(bytes) = read_bounded(&root.join("agents/openai.yaml"), 32 * 1024) {
            let interface = parse_interface(&bytes);
            if let Some(value) = interface["displayName"].as_str() {
                display_name = value.into();
            }
            if let Some(value) = interface["shortDescription"].as_str() {
                short_description = value.into();
            }
            for key in ["iconSmall", "iconLarge"] {
                if let Some(path) = interface[key].as_str() {
                    if let Ok(path) = local_asset(&root, path) {
                        if let Ok(image) = crate::integration_icons::from_path(&path) {
                            icon = json!(image);
                            break;
                        }
                    }
                }
            }
        }
    }
    json!({"displayName":display_name,"shortDescription":short_description,"icon":icon})
}
pub fn detail(manager: &AgentManager, id: &str) -> Result<Value, String> {
    let skill = manager
        .all_skills_for_session(&AgentSession::draft())
        .into_iter()
        .find(|skill| skill.id == id)
        .ok_or("Skill no longer exists")?;
    let mut value = list(manager)?
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .cloned()
        .ok_or("Skill no longer exists")?;
    if skill.source == "hStudio" {
        value["content"] = json!(markdown_body(&crate::system_skills::resource(
            &skill.name,
            "SKILL.md"
        )?));
        value["files"] = json!(["SKILL.md"]);
    } else {
        let root = Path::new(&skill.source).join(&skill.name);
        let body = String::from_utf8(read_bounded(&root.join("SKILL.md"), 64 * 1024)?)
            .map_err(|_| "SKILL.md must contain UTF-8 text")?;
        value["content"] = json!(markdown_body(&body));
        let mut files = WalkDir::new(&root)
            .follow_links(false)
            .max_depth(12)
            .into_iter()
            .take(MAX_SKILL_ENTRIES + 1)
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file() && !private_marker(entry.path()))
            .filter_map(|entry| {
                entry
                    .path()
                    .strip_prefix(&root)
                    .ok()
                    .map(|path| path.to_string_lossy().replace('\\', "/"))
            })
            .take(MAX_SKILL_FILES)
            .collect::<Vec<_>>();
        files.sort();
        value["files"] = json!(files);
    }
    Ok(value)
}
pub fn import(data_dir: &Path, source: &Path) -> Result<String, String> {
    let review = review(source)?;
    import_reviewed(
        data_dir,
        source,
        review["revision"].as_str().ok_or("Invalid skill review")?,
    )
}
pub fn import_reviewed(
    data_dir: &Path,
    source: &Path,
    expected_revision: &str,
) -> Result<String, String> {
    let source = source
        .canonicalize()
        .map_err(|_| "The selected skill folder is unavailable")?;
    if !source.is_dir() {
        return Err("Choose a skill folder".into());
    }
    let name = package_name(&source)?;
    let directory = data_dir.join("agent/skills");
    crate::agent_providers::private_directory(&directory)?;
    let target = directory.join(&name);
    if target.exists() {
        return Err("A skill with this name is already installed. Remove it before importing a replacement.".into());
    }
    let stage = directory.join(format!(".import-{}", uuid::Uuid::new_v4()));
    crate::agent_providers::private_directory(&stage)?;
    let result = (|| {
        let mut total = 0u64;
        let mut files = 0usize;
        let mut entries = 0usize;
        for entry in WalkDir::new(&source).follow_links(false).max_depth(12) {
            let entry = entry.map_err(|_| "Cannot read the complete skill package")?;
            if entry.path() == source || private_marker(entry.path()) {
                continue;
            }
            entries += 1;
            if entries > MAX_SKILL_ENTRIES {
                return Err("Skill package contains too many folders and files".into());
            }
            if entry.depth() == 12
                && entry.file_type().is_dir()
                && fs::read_dir(entry.path())
                    .map_err(|_| "Cannot inspect skill folder")?
                    .next()
                    .is_some()
            {
                return Err("Skill package nesting exceeds its limit".into());
            }
            if entry.file_type().is_symlink() {
                return Err("Skill packages cannot contain symbolic links".into());
            }
            let relative = entry
                .path()
                .strip_prefix(&source)
                .map_err(|_| "Invalid skill package path")?;
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Unsafe skill package path".into());
            }
            let destination = stage.join(relative);
            if entry.file_type().is_dir() {
                crate::agent_providers::private_directory(&destination)?;
            } else if entry.file_type().is_file() {
                let size = entry
                    .metadata()
                    .map_err(|_| "Cannot inspect skill file")?
                    .len();
                total = total
                    .checked_add(size)
                    .ok_or("Skill package exceeds its size limit")?;
                files += 1;
                if total > MAX_SKILL_BYTES || files > MAX_SKILL_FILES || size > MAX_SKILL_FILE_BYTES
                {
                    return Err(
                        "Skill package exceeds its limits (1,024 files, 8 MiB total, 2 MiB per file)"
                            .into(),
                    );
                }
                let content = read_bounded(entry.path(), MAX_SKILL_FILE_BYTES)?;
                let mut output = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)
                    .map_err(|_| "Cannot create imported skill file")?;
                output
                    .write_all(&content)
                    .map_err(|_| "Cannot copy the skill package")?;
                let copied = content.len() as u64;
                if copied > 2 * 1024 * 1024 {
                    return Err("Skill file grew beyond its size limit during import".into());
                }
                total = total - size + copied;
                if total > 8 * 1024 * 1024 {
                    return Err("Skill package grew beyond its size limit during import".into());
                }
                crate::agent_providers::protect_path(&destination, false)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if entry
                        .metadata()
                        .map_err(|_| "Cannot inspect skill permissions")?
                        .permissions()
                        .mode()
                        & 0o111
                        != 0
                    {
                        fs::set_permissions(&destination, fs::Permissions::from_mode(0o700))
                            .map_err(|_| "Cannot preserve skill script permissions")?;
                    }
                }
            } else {
                return Err("Skill packages may contain only regular files and folders".into());
            }
        }
        if review(&stage)?["revision"].as_str() != Some(expected_revision) {
            return Err("The skill package changed after review. Review its current contents before importing it.".into());
        }
        // Never execute imported scripts. The existing tool approval policy
        // applies if a selected skill later instructs the agent to run one.
        fs::rename(&stage, &target).map_err(|_| "Cannot install the skill package")?;
        Ok(name)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
pub fn delete(manager: &AgentManager, id: &str) -> Result<(), String> {
    let directory = manager.data_dir().join("agent/skills");
    let skill = manager
        .all_skills_for_session(&AgentSession::draft())
        .into_iter()
        .find(|skill| {
            skill.id == id
                && Path::new(&skill.source).canonicalize().ok() == directory.canonicalize().ok()
        })
        .ok_or("Only skills imported into hStudio can be removed here")?;
    let path = directory.join(&skill.name);
    if fs::symlink_metadata(&path)
        .map_err(|_| "Skill no longer exists")?
        .file_type()
        .is_symlink()
    {
        return Err("Refusing to remove a symbolic link".into());
    }
    disabled_ids(manager.data_dir())?;
    fs::remove_dir_all(path).map_err(|_| "Cannot remove this skill package")?;
    set_ids_enabled(manager.data_dir(), &[id.to_owned()], true)
}
pub fn install_bundled_rea(data_dir: &Path, package: &Path) -> Result<(), String> {
    let target = data_dir.join("agent/skills/reverse-engineer-anything");
    if target.exists() {
        return Ok(());
    }
    let source = WalkDir::new(package.join("node_modules/rea-agents"))
        .follow_links(false)
        .max_depth(8)
        .into_iter()
        .filter_map(Result::ok)
        .take(15000)
        .find(|entry| {
            entry.file_name() == "SKILL.md"
                && entry
                    .path()
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == "reverse-engineer-anything")
        });
    if let Some(source) = source {
        import(
            data_dir,
            source.path().parent().ok_or("Invalid REA skill package")?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openai_interface_metadata_controls_presentation_without_replacing_agent_instructions() {
        let root = std::env::temp_dir().join(format!(
            "hstudio-skill-presentation-{}",
            uuid::Uuid::new_v4()
        ));
        let source = root.join("source");
        fs::create_dir_all(source.join("agents")).unwrap();
        fs::create_dir_all(source.join("assets")).unwrap();
        fs::write(source.join("SKILL.md"),"---\nname: figma\ndescription: Agent routing description kept independently from the UI.\n---\n# Figma workflow\n\nRead the selected design.\n").unwrap();
        fs::write(source.join("agents/openai.yaml"),"interface:\n  display_name: \"Figma\"\n  short_description: >-\n    Use Figma MCP for\n    design-to-code work\n  icon_small: \"./assets/icon.svg\"\n  icon_large: \"./assets/icon.png\"\n").unwrap();
        fs::write(source.join("assets/icon.svg"), "<svg onload='alert(1)'/>").unwrap();
        fs::write(source.join("assets/icon.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let data = root.join("data");
        let manager = AgentManager::new(&data).unwrap();
        import(&data, &source).unwrap();
        let row = list(&manager)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "figma")
            .cloned()
            .unwrap();
        assert_eq!(row["displayName"], "Figma");
        assert_eq!(
            row["shortDescription"],
            "Use Figma MCP for design-to-code work"
        );
        assert!(row["description"]
            .as_str()
            .unwrap()
            .starts_with("Agent routing"));
        assert!(row["icon"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        let id = row["id"].as_str().unwrap();
        let details = detail(&manager, id).unwrap();
        assert!(details["content"]
            .as_str()
            .unwrap()
            .starts_with("# Figma workflow"));
        assert!(!details["content"]
            .as_str()
            .unwrap()
            .contains("description:"));
        set_enabled(&manager, id, false).unwrap();
        assert!(data.join("agent/skills/figma/SKILL.md").is_file());
        assert!(!manager
            .skills_for_session(&AgentSession::draft())
            .iter()
            .any(|skill| skill.id == id));
        assert_eq!(detail(&manager, id).unwrap()["enabled"], false);
        delete(&manager, id).unwrap();
        assert!(!disabled_ids(&data).unwrap().contains(id));
        import(&data, &source).unwrap();
        assert!(manager
            .skills_for_session(&AgentSession::draft())
            .iter()
            .any(|skill| skill.id == id));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reference_heavy_skills_keep_safe_byte_limits_with_a_reasonable_file_count() {
        let root =
            std::env::temp_dir().join(format!("hstudio-reference-skill-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        fs::create_dir_all(source.join("references")).unwrap();
        fs::write(source.join("SKILL.md"),"---\nname: reference-library\ndescription: A bounded reference collection\n---\nLoad only relevant references.\n").unwrap();
        for index in 0..320 {
            fs::write(
                source.join("references").join(format!("{index}.md")),
                "A small reference.\n",
            )
            .unwrap();
        }
        let reviewed = review(&source).unwrap();
        assert_eq!(reviewed["files"].as_array().unwrap().len(), 321);
        import(&root.join("data"), &source).unwrap();
        assert!(root
            .join("data/agent/skills/reference-library/references/319.md")
            .is_file());
        for index in 320..MAX_SKILL_FILES {
            fs::write(
                source.join("references").join(format!("{index}.md")),
                "small",
            )
            .unwrap();
        }
        assert!(review(&source).unwrap_err().contains("limits"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reviewed_packages_copy_supporting_files_without_running_scripts() {
        let root =
            std::env::temp_dir().join(format!("hstudio-skill-import-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        fs::create_dir_all(source.join("scripts")).unwrap();
        fs::write(source.join("SKILL.md"),"---\nname: fixture-skill\ndescription: Test reviewed instructions\n---\nUse scripts/example.sh only when requested.").unwrap();
        fs::write(source.join("scripts/example.sh"), "exit 77").unwrap();
        assert_eq!(
            import(&root.join("data"), &source).unwrap(),
            "fixture-skill"
        );
        assert!(root
            .join("data/agent/skills/fixture-skill/scripts/example.sh")
            .is_file());
        assert!(import(&root.join("data"), &source).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn linked_files_cannot_escape_the_reviewed_package() {
        let root =
            std::env::temp_dir().join(format!("hstudio-skill-links-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: fixture\ndescription: Test\n---\n",
        )
        .unwrap();
        fs::write(root.join("private"), b"secret").unwrap();
        std::os::unix::fs::symlink(root.join("private"), source.join("linked")).unwrap();
        assert!(import(&root.join("data"), &source).is_err());
        assert!(!root.join("data/agent/skills/fixture").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
