//! Private hChat files, including image artifacts saved by older versions.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

pub const MAX_ARTIFACT_BYTES: usize = 10 * 1024 * 1024;
static STORE: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactRef {
    pub id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactData {
    pub mime_type: String,
    pub data_base64: String,
    pub file_name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArtifactMetadata {
    session_id: String,
    extension: String,
    #[serde(default)]
    file_name: Option<String>,
    // Present only for explicit file-reference previews. A hash keeps the
    // original host path out of private attachment metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference_key: Option<String>,
}

#[cfg(unix)]
pub(crate) fn read_attachment_file(path: &Path) -> Result<Vec<u8>, String> {
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{ffi::OsStrExt, fs::OpenOptionsExt},
        },
    };

    let limit = MAX_ARTIFACT_BYTES as u64;
    let metadata = fs::symlink_metadata(path).map_err(|_| "The file is unavailable")?;
    check_regular(&metadata, limit)?;
    let root = Path::new("/");
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "The attachment path must be absolute")?;
    let mut components = relative.components().peekable();
    let mut current = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)
        .map_err(|_| "Cannot open the attachment folder")?;
    while let Some(component) = components.next() {
        let std::path::Component::Normal(name) = component else {
            return Err("The attachment path must be normalized".into());
        };
        let name = CString::new(name.as_bytes()).map_err(|_| "Invalid attachment path")?;
        let mut flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        if components.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        // Keep each parent descriptor open until its child has been resolved.
        let fd = unsafe { libc::openat(current.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err("Cannot open the attachment".into());
        }
        current = unsafe { fs::File::from_raw_fd(fd) };
    }
    read_bounded(current, limit)
}

#[cfg(windows)]
pub(crate) fn read_attachment_file(path: &Path) -> Result<Vec<u8>, String> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let limit = MAX_ARTIFACT_BYTES as u64;
    let file = open_regular(path, limit)?;
    let mut actual = vec![0u16; 32768];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            actual.as_mut_ptr(),
            actual.len() as u32,
            0,
        )
    } as usize;
    if length == 0
        || length >= actual.len()
        || PathBuf::from(OsString::from_wide(&actual[..length])) != path
    {
        return Err("The attachment path changed while being read".into());
    }
    read_bounded(file, limit)
}

fn ordinary(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    read_bounded(open_regular(path, limit)?, limit)
}

fn open_regular(path: &Path, limit: u64) -> Result<fs::File, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| "The file is unavailable")?;
    check_regular(&metadata, limit)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
        .open(path)
        .map_err(|_| "Cannot open the file".into())
}

fn read_bounded(file: fs::File, limit: u64) -> Result<Vec<u8>, String> {
    check_regular(
        &file.metadata().map_err(|_| "Cannot inspect the file")?,
        limit,
    )?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read the file")?;
    if bytes.len() as u64 > limit {
        return Err("The file exceeds the attachment size limit".into());
    }
    Ok(bytes)
}

fn check_regular(metadata: &fs::Metadata, limit: u64) -> Result<(), String> {
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Only regular files can be attached".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("Attachments cannot use reparse points".into());
        }
    }
    if metadata.len() > limit {
        return Err("The file exceeds the attachment size limit".into());
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Cannot create the attachment")?;
    let result = crate::agent_providers::protect_path(path, false).and_then(|()| {
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Cannot save the attachment".into())
    });
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn image_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else {
        None
    }
}

pub(crate) fn mime_type(bytes: &[u8]) -> &'static str {
    if let Some((_, mime)) = image_format(bytes) {
        mime
    } else if bytes.starts_with(b"%PDF-") {
        "application/pdf"
    } else if std::str::from_utf8(bytes).is_ok_and(|text| {
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    }) {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

fn check_file_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > 255
        || matches!(name, "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err("Invalid attachment file name".into());
    }
    Ok(())
}

pub fn store_artifact(
    data: &Path,
    session_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> Result<ArtifactRef, String> {
    artifact_id(session_id)?;
    check_file_name(file_name)?;
    if bytes.len() > MAX_ARTIFACT_BYTES {
        return Err("Attachments can be up to 10 MiB each".into());
    }
    let _guard = STORE.lock().map_err(|_| "Attachment storage is busy")?;
    let directory = artifacts_directory(data, true)?;
    let id = Uuid::new_v4().to_string();
    store_new_artifact(&directory, session_id, file_name, bytes, id, None)
}

fn store_new_artifact(
    directory: &Path,
    session_id: &str,
    file_name: &str,
    bytes: &[u8],
    id: String,
    reference_key: Option<String>,
) -> Result<ArtifactRef, String> {
    let metadata = ArtifactMetadata {
        session_id: session_id.into(),
        extension: "bin".into(),
        file_name: Some(file_name.into()),
        reference_key,
    };
    let metadata_bytes =
        serde_json::to_vec(&metadata).map_err(|_| "Cannot record attachment metadata")?;
    let path = directory.join(format!("{id}.bin"));
    write_private(&path, bytes)?;
    if let Err(error) = write_private(&directory.join(format!("{id}.json")), &metadata_bytes) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(ArtifactRef {
        id,
        file_name: file_name.into(),
        mime_type: mime_type(bytes).into(),
        size_bytes: bytes.len() as u64,
    })
}

/// Reopening a host reference reuses its immutable snapshot. Replacing that
/// file creates a new snapshot and retires only the old reference-only copy;
/// ordinary uploaded/generated attachments retain their existing lifetime.
pub(crate) fn store_reference_artifact(
    data: &Path,
    session_id: &str,
    source: &Path,
    file_name: &str,
    bytes: &[u8],
) -> Result<ArtifactRef, String> {
    use sha2::{Digest, Sha256};
    artifact_id(session_id)?;
    check_file_name(file_name)?;
    if bytes.len() > MAX_ARTIFACT_BYTES {
        return Err("Attachments can be up to 10 MiB each".into());
    }
    let mut source_hash = Sha256::new();
    for part in [
        b"hstudio-reference-v1".as_slice(),
        session_id.as_bytes(),
        source.as_os_str().as_encoded_bytes(),
    ] {
        source_hash.update((part.len() as u64).to_le_bytes());
        source_hash.update(part);
    }
    let key = format!("{:x}", source_hash.finalize());
    let mut snapshot_hash = Sha256::new();
    snapshot_hash.update(key.as_bytes());
    snapshot_hash.update((file_name.len() as u64).to_le_bytes());
    snapshot_hash.update(file_name.as_bytes());
    snapshot_hash.update(bytes);
    let hash = snapshot_hash.finalize();
    let mut id_bytes = [0; 16];
    id_bytes.copy_from_slice(&hash[..16]);
    id_bytes[6] = (id_bytes[6] & 0x0f) | 0x80; // Application-defined UUIDv8.
    id_bytes[8] = (id_bytes[8] & 0x3f) | 0x80;
    let id = Uuid::from_bytes(id_bytes).to_string();
    let _guard = STORE.lock().map_err(|_| "Attachment storage is busy")?;
    let directory = artifacts_directory(data, true)?;
    if fs::symlink_metadata(directory.join(format!("{id}.json"))).is_ok() {
        let saved = metadata(&directory, &id)?;
        if saved.session_id != session_id
            || saved.reference_key.as_deref() != Some(&key)
            || saved.file_name.as_deref() != Some(file_name)
            || saved.extension != "bin"
            || ordinary(
                &directory.join(format!("{id}.bin")),
                MAX_ARTIFACT_BYTES as u64,
            )? != bytes
        {
            return Err("The saved file preview is inconsistent".into());
        }
        return Ok(ArtifactRef {
            id,
            file_name: file_name.into(),
            mime_type: mime_type(bytes).into(),
            size_bytes: bytes.len() as u64,
        });
    }
    let result = store_new_artifact(
        &directory,
        session_id,
        file_name,
        bytes,
        id.clone(),
        Some(key.clone()),
    )?;
    // A reference normally stays out of model history. If its ID has since
    // been explicitly included in a saved message, preserve that snapshot too.
    // An unreadable session also keeps the old copy rather than guessing.
    if let Ok(session) = ordinary(
        &data
            .join("agent/sessions")
            .join(format!("{session_id}.json")),
        8 * 1024 * 1024,
    ) {
        if let Ok(entries) = fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(old_id) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
                    continue;
                };
                if old_id == id
                    || artifact_id(old_id).is_err()
                    || session
                        .windows(old_id.len())
                        .any(|part| part == old_id.as_bytes())
                {
                    continue;
                }
                if let Ok(old) = metadata(&directory, old_id) {
                    if old.session_id == session_id && old.reference_key.as_deref() == Some(&key) {
                        let _ = remove_files(&directory, old_id, &old.extension);
                    }
                }
            }
        }
    }
    Ok(result)
}

fn artifacts_directory(data: &Path, create: bool) -> Result<PathBuf, String> {
    for directory in [data.join("agent"), data.join("agent/artifacts")] {
        match fs::symlink_metadata(&directory) {
            Ok(metadata) => {
                if !metadata.is_dir() || metadata.file_type().is_symlink() {
                    return Err("Attachment storage must use ordinary folders".into());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err("Attachment storage cannot use a reparse point".into());
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                crate::agent_providers::private_directory(&directory)?;
            }
            Err(_) => return Err("Attachment storage is unavailable".into()),
        }
    }
    Ok(data.join("agent/artifacts"))
}

fn artifact_id(id: &str) -> Result<(), String> {
    if Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        Ok(())
    } else {
        Err("Invalid attachment ID".into())
    }
}

fn metadata(directory: &Path, id: &str) -> Result<ArtifactMetadata, String> {
    artifact_id(id)?;
    let metadata: ArtifactMetadata =
        serde_json::from_slice(&ordinary(&directory.join(format!("{id}.json")), 4096)?)
            .map_err(|_| "Invalid attachment metadata")?;
    match (metadata.extension.as_str(), metadata.file_name.as_deref()) {
        ("bin", Some(name)) => check_file_name(name)?,
        ("png" | "jpg" | "webp", None) => {}
        _ => return Err("Invalid attachment format".into()),
    }
    Ok(metadata)
}

pub fn read_artifact_bytes(
    data: &Path,
    id: &str,
    session_id: Option<&str>,
) -> Result<(ArtifactRef, Vec<u8>), String> {
    read_artifact_bytes_for(data, id, session_id, false)
}

/// File-reference previews belong to the host UI, even when their UUID is
/// known. Only conversation uploads and generated/attached files are shared.
pub(crate) fn read_shared_artifact_bytes(
    data: &Path,
    id: &str,
) -> Result<(ArtifactRef, Vec<u8>), String> {
    read_artifact_bytes_for(data, id, None, true)
}

fn read_artifact_bytes_for(
    data: &Path,
    id: &str,
    session_id: Option<&str>,
    shared: bool,
) -> Result<(ArtifactRef, Vec<u8>), String> {
    let _guard = STORE.lock().map_err(|_| "Attachment storage is busy")?;
    let directory = artifacts_directory(data, false)?;
    let meta = metadata(&directory, id)?;
    if shared && meta.reference_key.is_some() {
        return Err("Attachment unavailable in remote chat".into());
    }
    if session_id.is_some_and(|expected| meta.session_id != expected) {
        return Err("This attachment does not belong to the requested chat".into());
    }
    let bytes = ordinary(
        &directory.join(format!("{id}.{}", meta.extension)),
        MAX_ARTIFACT_BYTES as u64,
    )?;
    if meta.extension != "bin"
        && image_format(&bytes).is_none_or(|(extension, _)| extension != meta.extension)
    {
        return Err("The saved image does not match its format".into());
    }
    Ok((
        ArtifactRef {
            id: id.into(),
            file_name: meta
                .file_name
                .unwrap_or_else(|| format!("{id}.{}", meta.extension)),
            mime_type: mime_type(&bytes).into(),
            size_bytes: bytes.len() as u64,
        },
        bytes,
    ))
}

pub(crate) fn artifact_path(
    data: &Path,
    id: &str,
    session_id: Option<&str>,
) -> Result<PathBuf, String> {
    let directory = artifacts_directory(data, false)?;
    let meta = metadata(&directory, id)?;
    if session_id.is_some_and(|expected| meta.session_id != expected) {
        return Err("This attachment does not belong to the requested chat".into());
    }
    let path = directory.join(format!("{id}.{}", meta.extension));
    check_regular(
        &fs::symlink_metadata(&path).map_err(|_| "Attachment unavailable")?,
        MAX_ARTIFACT_BYTES as u64,
    )?;
    Ok(path)
}

pub fn read_artifact(data: &Path, id: &str) -> Result<ArtifactData, String> {
    let (artifact, bytes) = read_artifact_bytes(data, id, None)?;
    Ok(ArtifactData {
        mime_type: artifact.mime_type,
        file_name: artifact.file_name,
        data_base64: STANDARD.encode(bytes),
    })
}

pub(crate) fn read_shared_artifact(data: &Path, id: &str) -> Result<ArtifactData, String> {
    let (artifact, bytes) = read_shared_artifact_bytes(data, id)?;
    Ok(ArtifactData {
        mime_type: artifact.mime_type,
        file_name: artifact.file_name,
        data_base64: STANDARD.encode(bytes),
    })
}

fn remove_files(directory: &Path, id: &str, extension: &str) -> Result<(), String> {
    match fs::remove_file(directory.join(format!("{id}.{extension}"))) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Cannot delete the attachment file".into()),
    }
    fs::remove_file(directory.join(format!("{id}.json")))
        .map_err(|_| "Cannot delete attachment metadata".into())
}

pub fn remove_artifact(data: &Path, session_id: &str, id: &str) -> Result<(), String> {
    let _guard = STORE.lock().map_err(|_| "Attachment storage is busy")?;
    let directory = artifacts_directory(data, false)?;
    let meta = metadata(&directory, id)?;
    if meta.session_id != session_id {
        return Err("This attachment does not belong to the requested chat".into());
    }
    remove_files(&directory, id, &meta.extension)
}

pub fn delete_session_artifacts(data: &Path, session_id: &str) -> Result<(), String> {
    let _guard = STORE.lock().map_err(|_| "Attachment storage is busy")?;
    if !data.join("agent/artifacts").exists() {
        return Ok(());
    }
    let directory = artifacts_directory(data, false)?;
    for entry in fs::read_dir(&directory).map_err(|_| "Cannot inspect this chat's attachments")? {
        let path = entry.map_err(|_| "Cannot inspect an attachment")?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|id| id.to_str())
            .filter(|id| artifact_id(id).is_ok())
        else {
            continue;
        };
        let meta = metadata(&directory, id)?;
        if meta.session_id == session_id {
            remove_files(&directory, id, &meta.extension)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_are_private_to_their_chat_and_old_images_still_load() {
        let directory = std::env::temp_dir().join(format!("hstudio-artifacts-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(directory.clone());
        let chat = Uuid::new_v4().to_string();
        let other_chat = Uuid::new_v4().to_string();
        assert!(store_artifact(&directory, &chat, "../wrong", b"test").is_err());
        let item = store_artifact(&directory, &chat, "Report à vérifier.pdf", b"%PDF-1.7").unwrap();
        assert_eq!(item.mime_type, "application/pdf");
        assert!(read_artifact_bytes(&directory, &item.id, Some(&other_chat)).is_err());
        assert!(remove_artifact(&directory, &other_chat, &item.id).is_err());
        let (reference, bytes) = read_artifact_bytes(&directory, &item.id, Some(&chat)).unwrap();
        assert_eq!(reference.file_name, item.file_name);
        assert_eq!(bytes, b"%PDF-1.7");
        let old_id = Uuid::new_v4().to_string();
        let old_path = directory.join("agent/artifacts");
        fs::write(old_path.join(format!("{old_id}.png")), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(
            old_path.join(format!("{old_id}.json")),
            serde_json::json!({"sessionId":other_chat,"extension":"png"}).to_string(),
        )
        .unwrap();
        assert_eq!(
            read_artifact(&directory, &old_id).unwrap().mime_type,
            "image/png"
        );
        delete_session_artifacts(&directory, &chat).unwrap();
        assert!(read_artifact(&directory, &item.id).is_err());
        assert!(read_artifact(&directory, &old_id).is_ok());
    }
}
