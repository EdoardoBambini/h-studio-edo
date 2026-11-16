//! Explicit, read-only user actions on references in chat. These never add model
//! tools, execute files, fetch network paths, or change the conversation context.
use super::*;

const DIRECTORY_LIMIT: usize = 300;

fn display_path(path: &Path) -> String {
    let value = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    if let Some(local) = value.strip_prefix(r"\\?\") {
        // Windows canonicalization adds this filesystem prefix to local drive
        // paths. Keep user-facing paths readable and reusable as references.
        if local.as_bytes().get(1) == Some(&b':') {
            return local.into();
        }
    }
    value
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReferenceEntry {
    name: String,
    path: String,
    is_directory: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum OpenReference {
    File {
        path: String,
        artifact: crate::agent_images::ArtifactRef,
    },
    Directory {
        path: String,
        entries: Vec<ReferenceEntry>,
        truncated: bool,
    },
}

fn permitted(data: &Path, path: &Path) -> Result<(), String> {
    if path.starts_with(data)
        || path.components().any(
            |part| matches!(part, Component::Normal(name) if blocked_name(&name.to_string_lossy())),
        )
    {
        return Err(
            "Application data and common credential files cannot be opened from chat references"
                .into(),
        );
    }
    Ok(())
}

impl AgentManager {
    /// Resolve with the host's actual OS and the selected chat's working folder.
    /// A scheme or UNC path can cause network access rather than a local read.
    pub(crate) fn reference_path(&self, session_id: &str, value: &str) -> Result<PathBuf, String> {
        let session = self.get(session_id)?;
        #[cfg(windows)]
        let value = value
            .strip_prefix(r"\\?\")
            .filter(|local| local.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(value);
        if value.is_empty()
            || value.len() > 4096
            || value.chars().any(char::is_control)
            || value.starts_with("\\\\")
            || value.starts_with("//")
            || value.contains("://")
        {
            return Err("Choose a local file or folder path on this computer".into());
        }
        let root = if Path::new(value).is_absolute()
            || value == "~"
            || value.starts_with("~/")
            || value.starts_with("~\\")
        {
            // An unavailable project must not prevent opening an absolute path.
            PathBuf::new()
        } else {
            working_directory(&session)?
        };
        let home = || working_directory(&AgentSession::draft());
        let expanded = if value == "~" {
            home()?
        } else if let Some(relative) = value
            .strip_prefix("~/")
            .or_else(|| value.strip_prefix("~\\"))
        {
            home()?.join(relative)
        } else {
            root.join(value)
        };
        let data = self
            .data_dir()
            .canonicalize()
            .map_err(|_| "Chat storage is unavailable")?;
        permitted(&data, &expanded)?;
        let path = filesystem_path(&root, &expanded.to_string_lossy(), false)?;
        permitted(&data, &path)?;
        Ok(path)
    }

    pub(crate) fn open_reference(
        &self,
        session_id: &str,
        value: &str,
    ) -> Result<OpenReference, String> {
        let path = self.reference_path(session_id, value)?;
        let display = display_path(&path);
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|_| "This file or folder is no longer available")?;
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            return Err("The file or folder changed while being opened".into());
        }
        if metadata.is_dir() {
            let data = self
                .data_dir()
                .canonicalize()
                .map_err(|_| "Chat storage is unavailable")?;
            let mut entries = Vec::new();
            let mut truncated = false;
            for item in std::fs::read_dir(&path)
                .map_err(|_| "This folder is not accessible to the provider account")?
            {
                let Ok(item) = item else { continue };
                let candidate = item.path();
                if permitted(&data, &candidate).is_err() {
                    continue;
                }
                let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
                    continue;
                };
                if meta.file_type().is_symlink()
                    || is_reparse(&meta)
                    || !(meta.is_dir() || meta.is_file())
                {
                    continue;
                }
                if entries.len() == DIRECTORY_LIMIT {
                    truncated = true;
                    break;
                }
                entries.push(ReferenceEntry {
                    name: item.file_name().to_string_lossy().into_owned(),
                    path: display_path(&candidate),
                    is_directory: meta.is_dir(),
                    size_bytes: meta.is_file().then_some(meta.len()),
                });
            }
            entries.sort_by(|a, b| {
                b.is_directory
                    .cmp(&a.is_directory)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.name.cmp(&b.name))
            });
            if path.canonicalize().ok().as_deref() != Some(path.as_path()) {
                return Err("The folder changed while being opened".into());
            }
            return Ok(OpenReference::Directory {
                path: display,
                entries,
                truncated,
            });
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or("Invalid file name")?;
        // The same no-follow regular-file reader and size bound as attach_file.
        let bytes = crate::agent_images::read_attachment_file(&path)?;
        let artifact = crate::agent_images::store_reference_artifact(
            self.data_dir(),
            session_id,
            &path,
            name,
            &bytes,
        )?;
        if self.get(session_id).is_err() {
            let _ = crate::agent_images::remove_artifact(self.data_dir(), session_id, &artifact.id);
            return Err("This conversation is no longer available".into());
        }
        Ok(OpenReference::File {
            path: display,
            artifact,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture {
        root: PathBuf,
        manager: AgentManager,
        chat: AgentSession,
    }
    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("hstudio-reference-test-{}", Uuid::new_v4()));
            std::fs::create_dir_all(root.join("work")).unwrap();
            let manager = AgentManager::new(&root.join("data")).unwrap();
            let chat = manager
                .create(
                    root.join("work").to_string_lossy().into_owned(),
                    "fixture".into(),
                )
                .unwrap();
            Self {
                root,
                manager,
                chat,
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    #[test]
    fn explicit_reference_reads_relative_files_into_session_owned_artifacts() {
        let f = Fixture::new();
        std::fs::write(f.root.join("work/report.txt"), "Referenced report").unwrap();
        let OpenReference::File { path, artifact } =
            f.manager.open_reference(&f.chat.id, "report.txt").unwrap()
        else {
            panic!("file expected")
        };
        assert!(path.ends_with("report.txt"));
        assert_eq!(artifact.file_name, "report.txt");
        let (_, bytes) = crate::agent_images::read_artifact_bytes(
            f.manager.data_dir(),
            &artifact.id,
            Some(&f.chat.id),
        )
        .unwrap();
        assert_eq!(bytes, b"Referenced report");
        assert!(crate::agent_images::read_artifact_bytes(
            f.manager.data_dir(),
            &artifact.id,
            Some(&Uuid::new_v4().to_string())
        )
        .is_err());
        f.manager.delete(&f.chat.id).unwrap();
        assert!(crate::agent_images::read_artifact(f.manager.data_dir(), &artifact.id).is_err());
    }
    #[test]
    fn reopening_reuses_preview_and_file_changes_replace_only_reference_snapshots() {
        let f = Fixture::new();
        let file = f.root.join("work/report.txt");
        std::fs::write(&file, "Original").unwrap();
        let open = || match f.manager.open_reference(&f.chat.id, "report.txt").unwrap() {
            OpenReference::File { artifact, .. } => artifact,
            _ => panic!("file expected"),
        };
        let first = open();
        for _ in 0..4 {
            assert_eq!(first.id, open().id);
        }
        let uploaded = crate::agent_images::store_artifact(
            f.manager.data_dir(),
            &f.chat.id,
            "report.txt",
            b"Original",
        )
        .unwrap();
        std::fs::write(&file, "Modified").unwrap();
        let changed = open();
        assert_ne!(first.id, changed.id);
        assert_eq!(changed.id, open().id);
        assert!(crate::agent_images::read_artifact(f.manager.data_dir(), &first.id).is_err());
        let (_, preserved) = crate::agent_images::read_artifact_bytes(
            f.manager.data_dir(),
            &uploaded.id,
            Some(&f.chat.id),
        )
        .unwrap();
        assert_eq!(preserved, b"Original");
        let (_, updated) = crate::agent_images::read_artifact_bytes(
            f.manager.data_dir(),
            &changed.id,
            Some(&f.chat.id),
        )
        .unwrap();
        assert_eq!(updated, b"Modified");
        assert_eq!(
            std::fs::read_dir(f.manager.data_dir().join("agent/artifacts"))
                .unwrap()
                .count(),
            4
        );
        let meta = std::fs::read_to_string(
            f.manager
                .data_dir()
                .join("agent/artifacts")
                .join(format!("{}.json", changed.id)),
        )
        .unwrap();
        assert!(!meta.contains(&file.to_string_lossy().to_string()));
    }
    #[test]
    fn file_references_block_credentials_app_data_invalid_chats_and_network_paths() {
        let f = Fixture::new();
        for name in [".env", "private.key", "id_ed25519"] {
            std::fs::write(f.root.join("work").join(name), "private").unwrap();
            assert!(f.manager.open_reference(&f.chat.id, name).is_err());
        }
        for path in [
            "https://example.com/file",
            "//server/share",
            "\\\\server\\share",
            "a\0b",
        ] {
            assert!(f.manager.open_reference(&f.chat.id, path).is_err());
        }
        let private = f.manager.data_dir().join("settings.json");
        std::fs::write(&private, "private").unwrap();
        assert!(f
            .manager
            .open_reference(&f.chat.id, &private.to_string_lossy())
            .is_err());
        assert!(f
            .manager
            .open_reference(&Uuid::new_v4().to_string(), ".")
            .is_err());
        let oversized = std::fs::File::create(f.root.join("work/huge.bin")).unwrap();
        oversized
            .set_len(crate::agent_images::MAX_ARTIFACT_BYTES as u64 + 1)
            .unwrap();
        assert!(f.manager.open_reference(&f.chat.id, "huge.bin").is_err());
    }
    #[test]
    fn folder_references_are_bounded_sorted_and_do_not_list_protected_entries() {
        let f = Fixture::new();
        std::fs::create_dir(f.root.join("work/folder")).unwrap();
        std::fs::create_dir(f.root.join("work/.ssh")).unwrap();
        std::fs::write(f.root.join("work/.env"), "secret").unwrap();
        for i in 0..DIRECTORY_LIMIT + 2 {
            std::fs::write(
                f.root.join("work").join(format!("file-{i:03}.txt")),
                "hello",
            )
            .unwrap();
        }
        let OpenReference::Directory {
            entries, truncated, ..
        } = f.manager.open_reference(&f.chat.id, ".").unwrap()
        else {
            panic!("directory expected")
        };
        assert!(truncated);
        assert_eq!(entries.len(), DIRECTORY_LIMIT);
        assert!(entries.iter().all(|entry| !entry.name.starts_with('.')));
        assert!(entries
            .windows(2)
            .all(|pair| pair[0].is_directory || !pair[1].is_directory));
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_disguise_protected_paths_and_directory_listing_skips_links() {
        let f = Fixture::new();
        let secret = f.root.join("work/.env");
        std::fs::write(&secret, "secret").unwrap();
        std::os::unix::fs::symlink(&secret, f.root.join("work/disguised.txt")).unwrap();
        assert!(f
            .manager
            .open_reference(&f.chat.id, "disguised.txt")
            .is_err());
        let OpenReference::Directory { entries, .. } =
            f.manager.open_reference(&f.chat.id, ".").unwrap()
        else {
            panic!("directory expected")
        };
        assert!(entries.is_empty());
    }
}
