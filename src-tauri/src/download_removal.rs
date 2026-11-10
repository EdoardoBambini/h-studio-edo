//! Remove history separately from completed model files. Only queue-owned partials
//! and their hash/UUID-qualified quarantine files are eligible for cleanup.
use super::*;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalProgress {
    pub completed_files: usize,
    pub total_files: usize,
}

pub async fn remove(
    downloads: Arc<Downloads>,
    id: String,
    progress: impl Fn(RemovalProgress) + Send + 'static,
) -> Result<(), String> {
    downloads.require_ready()?;
    let _files = downloads.file_gate.lock().await;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("hStudio is preparing to quit".into());
    }
    let job = downloads
        .jobs
        .lock()
        .map_err(lock_err)?
        .get(&id)
        .cloned()
        .ok_or("Download no longer exists")?;
    validate_job(&job)?;
    if active(&job.status)
        || downloads
            .cancellations
            .lock()
            .map_err(lock_err)?
            .contains_key(&id)
    {
        return Err("Wait for the download to stop before removing it".into());
    }
    let shared_partial = downloads
        .jobs
        .lock()
        .map_err(lock_err)?
        .values()
        .any(|other| {
            other.id != id
                && other.status != "completed"
                && partial_path(Path::new(&other.destination), &other.sha256)
                    == partial_path(Path::new(&job.destination), &job.sha256)
        });
    if let Some(current) = downloads.jobs.lock().map_err(lock_err)?.get_mut(&id) {
        if current.status != "completed" {
            current.status = "removing".into();
        }
        current.bytes_per_second = 0.0;
    }
    let group = downloads.groups.lock().map_err(lock_err)?.get(&id).cloned();
    let cleanup_job = job.clone();
    let result = tokio::task::spawn_blocking(move || {
        if cleanup_job.status == "completed" || shared_partial {
            progress(RemovalProgress {
                completed_files: 0,
                total_files: 0,
            });
            Ok(())
        } else if let Some(group) = group {
            groups::cleanup(&cleanup_job, &group, &progress)
        } else {
            cleanup(&cleanup_job, &progress)
        }
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result);
    if let Err(error) = result {
        let mut restored = job;
        restored.error = Some(
            format!("Cannot remove download: {error}")
                .chars()
                .take(2048)
                .collect(),
        );
        downloads
            .jobs
            .lock()
            .map_err(lock_err)?
            .insert(id, restored);
        let _ = downloads.persist();
        return Err(error);
    }
    downloads.jobs.lock().map_err(lock_err)?.remove(&id);
    let verified = downloads
        .verified_files
        .lock()
        .map_err(lock_err)?
        .remove(&id);
    let group = downloads.groups.lock().map_err(lock_err)?.remove(&id);
    if let Err(error) = downloads.persist() {
        if let Some(group) = group {
            downloads
                .groups
                .lock()
                .map_err(lock_err)?
                .insert(id.clone(), group);
        }
        downloads
            .jobs
            .lock()
            .map_err(lock_err)?
            .insert(id.clone(), job);
        if let Some(verified) = verified {
            downloads
                .verified_files
                .lock()
                .map_err(lock_err)?
                .insert(id, verified);
        }
        return Err(error);
    }
    Ok(())
}

fn cleanup(job: &DownloadJob, progress: &impl Fn(RemovalProgress)) -> Result<(), String> {
    let partial = partial_path(Path::new(&job.destination), &job.sha256);
    let parent = partial.parent().ok_or("Download folder is unavailable")?;
    match std::fs::metadata(parent) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            progress(RemovalProgress {
                completed_files: 0,
                total_files: 0,
            });
            return Ok(());
        }
        Err(error) => return Err(error.to_string()),
        Ok(_) => {}
    }
    // The persistent sidecar must stay: deleting it permits another process to
    // lock a different inode and write while a previous lock is still held.
    let _lock = PartialFileLock::acquire(&partial.with_extension("part.lock"))?;
    let mut paths = vec![];
    match std::fs::symlink_metadata(&partial) {
        Ok(_) => paths.push(partial.clone()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let prefix = format!(
        "{}.",
        partial
            .with_extension("")
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Invalid partial filename")?
    );
    for entry in std::fs::read_dir(parent).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|name| name.strip_suffix(".corrupt"))
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        {
            paths.push(entry.path());
        }
    }
    let total_files = paths.len();
    progress(RemovalProgress {
        completed_files: 0,
        total_files,
    });
    // Inspect every candidate before deleting any; never follow a replacement
    // link, delete a directory, or touch the published model/receipt.
    let identities = paths
        .iter()
        .map(|path| {
            open_download_file(path, false, false)
                .and_then(|handle| download_file_identity(&handle))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (index, (path, identity)) in paths.iter().zip(identities.iter()).enumerate() {
        let handle = open_download_file(path, false, false)?;
        if download_file_identity(&handle)? != *identity {
            return Err("The download partial changed during cleanup; try again".into());
        }
        check_partial_identity(path, *identity)?;
        std::fs::remove_file(path).map_err(|e| format!("Cannot remove partial file: {e}"))?;
        progress(RemovalProgress {
            completed_files: index + 1,
            total_files,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(status: &str) -> (PathBuf, Arc<Downloads>, DownloadJob) {
        let root =
            std::env::temp_dir().join(format!("hstudio-remove-download-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let downloads = Arc::new(Downloads::load(&root).unwrap());
        let job = DownloadJob {
            id: uuid::Uuid::new_v4().to_string(),
            repo: "owner/model".into(),
            file: "weights.gguf".into(),
            revision: "a".repeat(40),
            source_url: None,
            marketplace_source_id: None,
            destination: root.join("weights.gguf").to_string_lossy().into(),
            status: status.into(),
            downloaded_bytes: 3,
            total_bytes: 1024,
            bytes_per_second: 0.0,
            component: None,
            verification: None,
            sha256: "b".repeat(64),
            error: None,
        };
        downloads
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job.clone());
        downloads.persist().unwrap();
        (root, downloads, job)
    }
    #[test]
    fn cleanup_stays_busy_without_reserving_space_or_requesting_a_pause() {
        let (root, downloads, job) = fixture("removing");
        assert!(active(&job.status));
        assert_eq!(downloads.active_count().unwrap(), 0);
        assert_eq!(reserved_bytes(&downloads.jobs.lock().unwrap()), 0);
        let mut transfer = job.clone();
        transfer.id = uuid::Uuid::new_v4().to_string();
        transfer.status = "downloading".into();
        downloads.jobs.lock().unwrap().insert(transfer.id.clone(), transfer.clone());
        assert_eq!(downloads.active_count().unwrap(), 1);
        assert_eq!(reserved_bytes(&downloads.jobs.lock().unwrap()), transfer.total_bytes - transfer.downloaded_bytes);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn incomplete_cleanup_reports_actual_files_and_preserves_models_and_other_files() {
        let (root, downloads, job) = fixture("failed");
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        let corrupt = partial.with_extension(format!("{}.corrupt", uuid::Uuid::new_v4()));
        let other = partial.with_extension("manual-note.corrupt");
        for path in [&partial, &corrupt, &other] {
            std::fs::write(path, b"partial").unwrap();
        }
        std::fs::write(&job.destination, b"published model must stay").unwrap();
        let receipt = Path::new(&job.destination).with_extension("gguf.source.json");
        std::fs::write(&receipt, b"receipt must stay").unwrap();
        let events = Arc::new(Mutex::new(vec![]));
        let capture = events.clone();
        remove(downloads.clone(), job.id.clone(), move |p| {
            capture
                .lock()
                .unwrap()
                .push((p.completed_files, p.total_files))
        })
        .await
        .unwrap();
        assert_eq!(*events.lock().unwrap(), vec![(0, 2), (1, 2), (2, 2)]);
        assert!(!partial.exists());
        assert!(!corrupt.exists());
        assert!(other.exists());
        assert_eq!(
            std::fs::read(&job.destination).unwrap(),
            b"published model must stay"
        );
        assert!(receipt.exists());
        assert!(downloads.jobs.lock().unwrap().is_empty());
        assert!(Downloads::load(&root)
            .unwrap()
            .jobs
            .lock()
            .unwrap()
            .is_empty());
        assert!(resume_existing(downloads, job)
            .await
            .unwrap_err()
            .contains("removed"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn completed_removal_only_forgets_history() {
        let (root, downloads, job) = fixture("completed");
        std::fs::write(&job.destination, b"keep").unwrap();
        remove(downloads.clone(), job.id, |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&job.destination).unwrap(), b"keep");
        assert!(downloads.jobs.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn active_or_still_finishing_downloads_cannot_be_removed() {
        let (root, downloads, job) = fixture("downloading");
        assert!(remove(downloads.clone(), job.id.clone(), |_| {})
            .await
            .is_err());
        downloads
            .jobs
            .lock()
            .unwrap()
            .get_mut(&job.id)
            .unwrap()
            .status = "paused".into();
        downloads
            .cancellations
            .lock()
            .unwrap()
            .insert(job.id.clone(), Arc::new(AtomicBool::new(false)));
        assert!(remove(downloads.clone(), job.id.clone(), |_| {})
            .await
            .is_err());
        assert!(downloads.jobs.lock().unwrap().contains_key(&job.id));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn shared_partials_are_kept_for_the_remaining_job() {
        let (root, downloads, job) = fixture("paused");
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        std::fs::write(&partial, b"keep shared bytes").unwrap();
        let mut second = job.clone();
        second.id = uuid::Uuid::new_v4().to_string();
        downloads
            .jobs
            .lock()
            .unwrap()
            .insert(second.id.clone(), second.clone());
        remove(downloads.clone(), job.id, |_| {}).await.unwrap();
        assert!(partial.exists());
        assert!(downloads.jobs.lock().unwrap().contains_key(&second.id));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn another_process_lock_keeps_the_partial_and_history() {
        let (root, downloads, job) = fixture("paused");
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        std::fs::write(&partial, b"keep locked bytes").unwrap();
        let lock = PartialFileLock::acquire(&partial.with_extension("part.lock")).unwrap();
        assert!(remove(downloads.clone(), job.id.clone(), |_| {})
            .await
            .is_err());
        assert!(partial.exists());
        assert_eq!(downloads.jobs.lock().unwrap()[&job.id].status, "paused");
        drop(lock);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn a_replacement_link_does_not_delete_its_target_or_history() {
        let (root, downloads, job) = fixture("paused");
        let target = root.join("other-file");
        std::fs::write(&target, b"keep").unwrap();
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        std::os::unix::fs::symlink(&target, &partial).unwrap();
        assert!(remove(downloads.clone(), job.id.clone(), |_| {})
            .await
            .is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"keep");
        assert_eq!(downloads.jobs.lock().unwrap()[&job.id].status, "paused");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn journal_failure_retains_the_record_and_verified_model() {
        let (root, downloads, job) = fixture("completed");
        std::fs::write(&job.destination, b"keep verified model").unwrap();
        let fingerprint = FileFingerprint::read(Path::new(&job.destination)).unwrap();
        downloads
            .verified_files
            .lock()
            .unwrap()
            .insert(job.id.clone(), fingerprint.clone());
        std::fs::rename(
            root.join("downloads.json"),
            root.join("downloads-backup.json"),
        )
        .unwrap();
        std::fs::create_dir(root.join("downloads.json")).unwrap();
        assert!(remove(downloads.clone(), job.id.clone(), |_| {})
            .await
            .is_err());
        assert_eq!(downloads.jobs.lock().unwrap()[&job.id].status, "completed");
        assert_eq!(
            downloads.verified_files.lock().unwrap()[&job.id],
            fingerprint
        );
        assert_eq!(
            std::fs::read(&job.destination).unwrap(),
            b"keep verified model"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interrupted_cleanup_restores_a_stopped_resumable_record() {
        let (root, downloads, job) = fixture("removing");
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        std::fs::write(&partial, b"remaining bytes").unwrap();
        downloads.persist().unwrap();
        let restored = Downloads::load(&root).unwrap();
        let jobs = restored.jobs.lock().unwrap();
        assert_eq!(jobs[&job.id].status, "paused");
        assert_eq!(jobs[&job.id].downloaded_bytes, 15);
        assert!(restored.cancellations.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
