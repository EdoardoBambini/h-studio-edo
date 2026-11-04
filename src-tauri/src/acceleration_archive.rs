//! Bounded extraction of integrity-pinned inference component archives.
use flate2::read::GzDecoder;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_FILES: usize = 8192;
const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;

pub(super) fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Acceleration setup cancelled".into())
    } else {
        Ok(())
    }
}
pub(super) fn safe_relative(value: &str) -> Result<PathBuf, String> {
    if value.is_empty()
        || value.len() > 1024
        || value
            .chars()
            .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
    {
        return Err("Unsafe acceleration archive path".into());
    }
    let value = value.trim_end_matches('/').trim_start_matches("./");
    let path = Path::new(value);
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err("Unsafe acceleration archive path".into());
        };
        let part = part.to_str().ok_or("Non-Unicode acceleration path")?;
        let stem = part.split('.').next().unwrap_or("").to_ascii_lowercase();
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || ["con", "prn", "aux", "nul"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err("Unsafe acceleration archive path".into());
        }
    }
    if path.as_os_str().is_empty() {
        return Err("Unsafe acceleration archive path".into());
    }
    Ok(path.to_owned())
}
fn include(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with(".dll")
        || name.ends_with(".dylib")
        || name.contains(".so")
        || name.eq("llama-server")
        || name.eq("llama-server.exe")
        || ["LICENSE", "LICENCE", "NOTICE", "COPYING"]
            .iter()
            .any(|p| name.to_ascii_uppercase().starts_with(p))
}
fn copy(
    source: &mut impl Read,
    target: &Path,
    expected: u64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if expected > MAX_FILE {
        return Err("Acceleration file exceeds its size limit".into());
    }
    fs::create_dir_all(target.parent().ok_or("Invalid extraction path")?)
        .map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    let mut copied = 0u64;
    let mut buffer = [0; 65536];
    loop {
        cancelled(cancel)?;
        let length = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if length == 0 {
            break;
        }
        copied = copied
            .checked_add(length as u64)
            .ok_or("Acceleration archive exceeds its size limit")?;
        if copied > expected {
            return Err("Acceleration file exceeds its declared size".into());
        }
        file.write_all(&buffer[..length])
            .map_err(|e| e.to_string())?;
    }
    if copied != expected {
        return Err("Acceleration archive is truncated".into());
    }
    Ok(())
}

pub(super) fn extract(
    archive: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>, String> {
    let mut names = HashSet::new();
    let mut files = vec![];
    let mut expanded = 0u64;
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    if archive
        .extension()
        .is_some_and(|extension| extension == "zip")
    {
        let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if zip.len() > MAX_FILES {
            return Err("Acceleration archive contains too many entries".into());
        }
        for index in 0..zip.len() {
            cancelled(cancel)?;
            let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
            let relative = safe_relative(entry.name())?;
            if !names.insert(relative.to_string_lossy().to_lowercase()) {
                return Err("Duplicate acceleration archive path".into());
            }
            let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
            if ![0, 0o100000, 0o040000].contains(&kind) {
                return Err("Acceleration ZIP contains a link or special file".into());
            }
            expanded = expanded
                .checked_add(entry.size())
                .ok_or("Oversized acceleration archive")?;
            if expanded > MAX_TOTAL || entry.size() > MAX_FILE {
                return Err("Acceleration archive exceeds its size limit".into());
            }
            if entry.is_dir() || !include(&relative) {
                continue;
            }
            let size = entry.size();
            copy(&mut entry, &destination.join(&relative), size, cancel)?;
            files.push(relative);
        }
    } else {
        let mut tar = tar::Archive::new(GzDecoder::new(
            fs::File::open(archive).map_err(|e| e.to_string())?,
        ));
        let mut aliases = BTreeMap::<PathBuf, PathBuf>::new();
        for (index, entry) in tar.entries().map_err(|e| e.to_string())?.enumerate() {
            cancelled(cancel)?;
            if index >= MAX_FILES {
                return Err("Acceleration archive contains too many entries".into());
            }
            let mut entry = entry.map_err(|e| e.to_string())?;
            let raw = entry.path().map_err(|e| e.to_string())?;
            let kind = entry.header().entry_type();
            if kind.is_dir() && (raw == Path::new(".") || raw.as_os_str().is_empty()) {
                continue;
            }
            let relative = safe_relative(raw.to_str().ok_or("Invalid acceleration path")?)?;
            if !names.insert(relative.to_string_lossy().to_lowercase()) {
                return Err("Duplicate acceleration archive path".into());
            }
            let size = entry.size();
            expanded = expanded
                .checked_add(size)
                .ok_or("Oversized acceleration archive")?;
            if expanded > MAX_TOTAL || size > MAX_FILE {
                return Err("Acceleration archive exceeds its size limit".into());
            }
            if kind.is_dir() {
                continue;
            }
            if kind.is_symlink() || kind.is_hard_link() {
                let target = entry
                    .link_name()
                    .map_err(|e| e.to_string())?
                    .ok_or("Missing acceleration link target")?;
                let target = safe_relative(target.to_str().ok_or("Invalid acceleration link")?)?;
                let target = if kind.is_symlink() {
                    relative.parent().unwrap_or(Path::new("")).join(target)
                } else {
                    target
                };
                if include(&relative) {
                    aliases.insert(relative, target);
                }
            } else if kind.is_file() {
                if include(&relative) {
                    copy(&mut entry, &destination.join(&relative), size, cancel)?;
                    files.push(relative);
                }
            } else {
                return Err("Acceleration archive contains a special file".into());
            }
        }
        for name in aliases.keys() {
            let mut target = name;
            let mut depth = 0;
            while let Some(next) = aliases.get(target) {
                target = next;
                depth += 1;
                if depth > 16 {
                    return Err("Invalid acceleration alias chain".into());
                }
            }
            if !files.contains(target) || !name.to_string_lossy().contains(".so") {
                return Err("Acceleration alias points outside its libraries".into());
            }
            let size = fs::metadata(destination.join(target))
                .map_err(|e| e.to_string())?
                .len();
            expanded = expanded
                .checked_add(size)
                .ok_or("Oversized acceleration aliases")?;
            if expanded > MAX_TOTAL {
                return Err("Acceleration aliases exceed their size limit".into());
            }
            let source = fs::File::open(destination.join(target)).map_err(|e| e.to_string())?;
            copy(
                &mut source.take(size),
                &destination.join(name),
                size,
                cancel,
            )?;
        }
        files.extend(aliases.into_keys());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_paths_and_reserved_names_without_creating_links() {
        for path in [
            "../library.so",
            "/library.so",
            "a/../../b",
            "C:/library.dll",
            "a\\b.dll",
            "CON.dll",
            "x/y.",
            "x/\n.so",
        ] {
            assert!(safe_relative(path).is_err(), "{path}");
        }
        assert_eq!(
            safe_relative("runtime/cuda/12/library.so.1").unwrap(),
            Path::new("runtime/cuda/12/library.so.1")
        );
    }
    #[test]
    fn extracts_regular_zip_and_rejects_case_collisions_and_cancellation() {
        use zip::write::SimpleFileOptions;
        let root =
            std::env::temp_dir().join(format!("hstudio-acceleration-zip-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("component.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.start_file("root/library.dll", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"library").unwrap();
        zip.finish().unwrap();
        let cancel = AtomicBool::new(false);
        let files = extract(&path, &root.join("good"), &cancel).unwrap();
        assert_eq!(files.len(), 1);
        cancel.store(true, Ordering::Relaxed);
        assert!(extract(&path, &root.join("cancelled"), &cancel)
            .unwrap_err()
            .contains("cancelled"));
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for name in ["lib.dll", "LIB.dll"] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();
        assert!(extract(&path, &root.join("duplicate"), &AtomicBool::new(false)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
