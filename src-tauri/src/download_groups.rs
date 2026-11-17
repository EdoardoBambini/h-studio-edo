//! One persistent transfer for a complete immutable model package.
//! A publication appears only after every member passes SHA-256 and any
//! format-specific checks. Partial packages stay in an owned staging directory.
use super::*;

const MAX_PARTS: usize = 1024;
const MARKER: &str = ".hstudio-split.json";
const RECEIPT_PART: &str = ".hstudio-split-receipt.part";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Part {
    pub file: String,
    pub size_bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SplitGroup {
    pub parts: Vec<Part>,
    #[serde(default)]
    pub verified: Vec<Option<FileFingerprint>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_recipe: Option<images::Recipe>,
}

fn split_name(file: &str) -> Option<(&str, usize, usize)> {
    let lower = file.to_ascii_lowercase();
    if !lower.ends_with(".gguf") {
        return None;
    }
    let stem = &file[..file.len() - 5];
    let (prefix, total) = stem.rsplit_once("-of-")?;
    let (base, index) = prefix.rsplit_once('-')?;
    if index.len() != 5
        || total.len() != 5
        || !index.bytes().all(|b| b.is_ascii_digit())
        || !total.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let index: usize = index.parse().ok()?;
    let total: usize = total.parse().ok()?;
    (total > 1 && total <= MAX_PARTS && index > 0 && index <= total).then_some((base, index, total))
}
fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
fn manifest_hash(repo: &str, revision: &str, parts: &[Part]) -> String {
    let mut hash = Sha256::new();
    for field in ["hstudio-gguf-split-v1", repo, revision] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    for part in parts {
        hash.update((part.file.len() as u64).to_le_bytes());
        hash.update(&part.file);
        hash.update(part.size_bytes.to_le_bytes());
        hash.update(&part.sha256);
    }
    format!("{:x}", hash.finalize())
}
fn total_size(parts: &[Part]) -> Result<u64, String> {
    parts.iter().try_fold(0u64, |total, part| {
        total
            .checked_add(part.size_bytes)
            .ok_or("Split model size overflow".into())
    })
}
fn validate_parts(parts: &[Part]) -> Result<(), String> {
    let first = parts.first().ok_or("A split model has no files")?;
    let (base, index, count) = split_name(&first.file).ok_or("Invalid split GGUF filename")?;
    if index != 1 || count != parts.len() {
        return Err("The repository does not contain the complete split GGUF set".into());
    }
    for (position, part) in parts.iter().enumerate() {
        validate_file(&part.file)?;
        let Some((member_base, member_index, member_count)) = split_name(&part.file) else {
            return Err("Invalid split GGUF member".into());
        };
        if member_base != base
            || member_index != position + 1
            || member_count != count
            || part.size_bytes == 0
            || !valid_hash(&part.sha256)
        {
            return Err(
                "Split GGUF files must have consecutive names, published sizes and SHA-256 values"
                    .into(),
            );
        }
    }
    total_size(parts)?;
    Ok(())
}
fn group_from_row(row: &Value) -> Result<SplitGroup, String> {
    let parts: Vec<Part> = serde_json::from_value(row["splitFiles"].clone())
        .map_err(|_| "Invalid split GGUF catalog entry")?;
    validate_parts(&parts)?;
    Ok(SplitGroup {
        verified: vec![None; parts.len()],
        parts,
        image_recipe: None,
    })
}
pub(super) fn inspection_parts(row: &Value) -> Result<Vec<(String, u64)>, String> {
    Ok(group_from_row(row)?
        .parts
        .into_iter()
        .map(|part| (part.file, part.size_bytes))
        .collect())
}
pub(super) fn basename(part: &Part) -> Result<&str, String> {
    part.file
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .ok_or("Invalid split filename".into())
}
fn published_dir(job: &DownloadJob) -> Result<&Path, String> {
    Path::new(&job.destination)
        .parent()
        .ok_or("Invalid split download folder".into())
}
fn staging_dir(job: &DownloadJob) -> Result<PathBuf, String> {
    Ok(published_dir(job)?.with_file_name(format!(".hstudio-split-{}.partial", job.sha256)))
}
fn lock_path(job: &DownloadJob) -> Result<PathBuf, String> {
    Ok(published_dir(job)?.with_file_name(format!(".hstudio-split-{}.lock", job.sha256)))
}

impl SplitGroup {
    fn filename(&self, part: &Part) -> Result<String, String> {
        if let Some(recipe) = &self.image_recipe {
            let index = self.parts.iter().position(|candidate| candidate == part)
                .ok_or("Unknown image download member")?;
            return recipe.filename(index);
        }
        basename(part).map(str::to_owned)
    }

    pub(super) fn validate(&self, job: &DownloadJob) -> Result<(), String> {
        if let Some(recipe) = &self.image_recipe {
            images::validate_group(recipe, job, &self.parts)?;
        } else {
            validate_parts(&self.parts)?;
            if job.marketplace_source_id.as_deref() == Some(images::SOURCE_ID)
                || job.file != self.parts[0].file
                || job.sha256 != manifest_hash(&job.repo, &job.revision, &self.parts)
                || published_dir(job)?.file_name().and_then(|s| s.to_str())
                    != Some(format!("split-{}", job.sha256).as_str())
            {
                return Err("The saved split download does not match its immutable manifest".into());
            }
        }
        if job.source_url.is_some()
            || job.total_bytes != total_size(&self.parts)?
            || Path::new(&job.destination)
                .file_name()
                .and_then(|s| s.to_str())
                != Some(basename(&self.parts[0])?)
            || self.verified.len() != self.parts.len()
        {
            return Err("The saved download does not match its immutable manifest".into());
        }
        Ok(())
    }
    pub(super) fn completed(&self, job: &DownloadJob) -> bool {
        if checked_parent(job).is_err()
            || own_directory(published_dir(job).unwrap_or(Path::new("")), job, self, false).is_err()
        {
            return false;
        }
        self.parts
            .iter()
            .zip(&self.verified)
            .all(|(part, verified)| {
                verified.as_ref().is_some_and(|expected| {
                    expected.size == part.size_bytes
                        && safe_fingerprint(
                            &published_dir(job)
                                .unwrap_or(Path::new(""))
                                .join(self.filename(part).unwrap_or_default()),
                        )
                        .as_ref()
                            == Some(expected)
                })
            })
    }
    pub(super) fn progress(&self, job: &DownloadJob) -> u64 {
        if checked_parent(job).is_err() {
            return 0;
        }
        let published = published_dir(job).unwrap_or(Path::new(""));
        let stage = if own_directory(published, job, self, false).is_ok() {
            published.to_path_buf()
        } else {
            staging_dir(job).unwrap_or_default()
        };
        if own_directory(&stage, job, self, false).is_err() {
            return 0;
        }
        self.parts.iter().fold(0u64, |total, part| {
            let path = stage.join(self.filename(part).unwrap_or_default());
            let length = safe_fingerprint(&path)
                .or_else(|| safe_fingerprint(&partial_path(&path, &part.sha256)))
                .map(|m| m.size.min(part.size_bytes))
                .unwrap_or(0);
            total.saturating_add(length)
        })
    }
}

/// Collapse a complete shard family into its first filename. Incomplete or
/// unverifiable sets remain visible with an explanation and cannot be started.
pub(super) fn catalog(files: Vec<Value>, repo: &str, revision: &str) -> Vec<Value> {
    let mut grouped: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();
    let mut output = Vec::new();
    for row in files {
        let name = row["name"].as_str().unwrap_or("");
        if let Some((base, _, count)) = split_name(name) {
            grouped
                .entry(format!("{base}:{count}"))
                .or_default()
                .push(row);
        } else {
            output.push(row);
        }
    }
    for (_, mut rows) in grouped {
        rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let mut row = rows[0].clone();
        let parts: Option<Vec<Part>> = rows
            .iter()
            .map(|row| {
                Some(Part {
                    file: row["name"].as_str()?.into(),
                    size_bytes: row["sizeBytes"].as_u64()?,
                    sha256: row["sha256"].as_str()?.to_lowercase(),
                })
            })
            .collect();
        match parts.filter(|parts| validate_parts(parts).is_ok()) {
            Some(parts) => {
                row["sizeBytes"] = json!(total_size(&parts).unwrap());
                row["sha256"] = json!(manifest_hash(repo, revision, &parts));
                row["splitCount"] = json!(parts.len());
                row["splitFiles"] = json!(parts);
                row["isAuxiliary"] = json!(crate::gguf::filename_role(
                    row["name"].as_str().unwrap_or("")
                )
                .is_auxiliary());
                row["unsupportedReason"] = row["compatibilityError"].clone();
            }
            None => {
                row["unsupportedReason"] = json!("This split model needs every consecutively numbered shard with published sizes and SHA-256 values. The repository does not provide a complete verified set.");
            }
        }
        output.push(row);
    }
    output.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    output
}

pub(super) fn restore_job(group: &SplitGroup, job: &mut DownloadJob) {
    job.bytes_per_second = 0.0;
    let completed = if group.image_recipe.is_some() {
        published_matches_receipt(job, group)
    } else {
        group.completed(job)
    };
    if completed {
        job.status = "completed".into();
        job.downloaded_bytes = job.total_bytes;
        job.error = None;
    } else {
        job.downloaded_bytes = group.progress(job);
        if active(&job.status) || job.status == "completed" {
            job.status = "paused".into();
            job.error = Some("Download interrupted. Resume to verify saved files and continue the same download.".into());
        }
    }
}

pub(super) async fn start(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
    local_models: Vec<crate::library::LocalModel>,
    options: StartOptions<'_>,
) -> Result<DownloadJob, String> {
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("A split download requires an immutable repository revision".into());
    }
    let fetched;
    let metadata = if let Some(metadata) = options.pinned_catalog {
        metadata
    } else {
        fetched = repository(&client, &repo, Some(&revision)).await?;
        &fetched
    };
    if metadata["revision"] != revision {
        return Err("The repository returned a different revision".into());
    }
    let row = metadata["files"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == file))
        .ok_or("Select the first shard of a complete split model")?;
    if let Some(reason) = row["unsupportedReason"].as_str() {
        return Err(reason.into());
    }
    let group = group_from_row(row)?;
    let sha = manifest_hash(&repo, &revision, &group.parts);
    let total = total_size(&group.parts)?;
    if local_models.iter().any(|model| {
        model.split
            && model.size_bytes == total
            && model.download_sha256.as_deref() == Some(&sha)
            && Path::new(&model.path).is_file()
    }) {
        return Err("This complete split model is already available locally".into());
    }
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|e| e.to_string())?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    let remote_parent = Path::new(&file).parent().ok_or("Invalid split path")?;
    let parent = directory.join(repo.replace('/', "--")).join(remote_parent);
    create_safe_parent(&directory, &parent)?;
    let destination = parent
        .join(format!("split-{sha}"))
        .join(basename(&group.parts[0])?);
    let job = DownloadJob {
        id: uuid::Uuid::new_v4().to_string(),
        repo,
        file,
        revision,
        source_url: None,
        marketplace_source_id: Some("huggingface".into()),
        destination: destination.to_string_lossy().into(),
        status: "queued".into(),
        downloaded_bytes: 0,
        total_bytes: total,
        bytes_per_second: 0.0,
        component: None,
        verification: None,
        sha256: sha,
        error: None,
    };
    register_with_queue(downloads, client, job, group, false, options.allow_queue).await
}

pub(super) fn create_safe_parent(root: &Path, parent: &Path) -> Result<(), String> {
    let mut current = root.to_path_buf();
    for component in parent
        .strip_prefix(root)
        .map_err(|_| "Split destination escaped the download folder")?
        .components()
    {
        let Component::Normal(name) = component else {
            return Err("Invalid split folder component".into());
        };
        current.push(name);
        match std::fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        let metadata = std::fs::symlink_metadata(&current).map_err(|e| e.to_string())?;
        if !real_directory(&metadata) {
            return Err("Split download folders cannot use links or special files".into());
        }
    }
    Ok(())
}

pub(super) async fn resume(
    downloads: Arc<Downloads>,
    client: Client,
    job: DownloadJob,
    group: SplitGroup,
) -> Result<DownloadJob, String> {
    group.validate(&job)?;
    // Every member stays pinned to the original revision and full content hash;
    // resuming never silently follows the repository's mutable main branch.
    register(downloads, client, job, group, true).await
}

async fn register(
    downloads: Arc<Downloads>,
    client: Client,
    job: DownloadJob,
    group: SplitGroup,
    retry: bool,
) -> Result<DownloadJob, String> {
    register_with_queue(downloads, client, job, group, retry, false).await
}

pub(super) async fn register_with_queue(
    downloads: Arc<Downloads>,
    client: Client,
    mut job: DownloadJob,
    group: SplitGroup,
    retry: bool,
    allow_queue: bool,
) -> Result<DownloadJob, String> {
    group.validate(&job)?;
    let _registration = downloads.file_gate.lock().await;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing. Downloads will remain paused".into());
    }
    let parent = checked_parent(&job)?;
    ensure_hard_link_support(&parent)?;
    if !retry && published_dir(&job)?.exists() && !empty_owned_publication(&job, &group)? {
        return Err("The model destination already exists; it will not be overwritten".into());
    }
    let previous = {
        let jobs = downloads.jobs.lock().map_err(lock_err)?;
        if retry && !jobs.contains_key(&job.id) {
            return Err("Download was removed".into());
        }
        jobs.values()
            .find(|old| old.destination == job.destination && old.sha256 == job.sha256)
            .cloned()
    };
    if let Some(previous) = &previous {
        job.id = previous.id.clone();
    }
    if downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .contains_key(&job.id)
    {
        return Err("This split download is still finishing its previous operation".into());
    }
    job.status = "queued".into();
    job.error = None;
    job.bytes_per_second = 0.0;
    job.downloaded_bytes = group.progress(&job);
    {
        let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
        if jobs
            .values()
            .any(|old| old.destination == job.destination && active(&old.status))
        {
            return Err("This split model is already downloading".into());
        }
        if !allow_queue && jobs
            .values()
            .filter(|old| transfer_active(&old.status))
            .count()
            >= 2
        {
            return Err("Wait for one of the two active downloads to finish".into());
        }
        if !jobs.contains_key(&job.id) && jobs.len() >= MAX_JOBS {
            return Err(
                "Download history is full; remove an old download before adding another".into(),
            );
        }
        let free = fs2::available_space(&parent).map_err(|e| e.to_string())?;
        let required = job
            .total_bytes
            .saturating_sub(job.downloaded_bytes)
            .saturating_add(reserved_bytes(&jobs))
            .saturating_add(SPACE_MARGIN);
        if free < required {
            return Err(
                "Insufficient disk space for the complete split model and the 2 GiB reserve".into(),
            );
        }
        jobs.insert(job.id.clone(), job.clone());
    }
    let previous_group = downloads
        .groups
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), group.clone());
    if let Err(error) = downloads.persist() {
        let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
        if let Some(previous) = previous {
            jobs.insert(previous.id.clone(), previous);
        } else {
            jobs.remove(&job.id);
        }
        let mut groups = downloads.groups.lock().map_err(lock_err)?;
        if let Some(previous) = previous_group {
            groups.insert(job.id.clone(), previous);
        } else {
            groups.remove(&job.id);
        }
        return Err(error);
    }
    let cancellation = Arc::new(AtomicBool::new(false));
    downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), cancellation.clone());
    let worker_state = downloads.clone();
    let worker_job = job.clone();
    tauri::async_runtime::spawn(async move {
        let result = async {
            let _slot = transfer_slot(&worker_state, &cancellation).await?;
            run_group(&worker_state, &client, &worker_job, &group, &cancellation).await
        }.await;
        if let Err(error) = result {
            let paused = cancellation.load(Ordering::Acquire);
            let bytes = group.progress(&worker_job);
            let _ = update(&worker_state, &worker_job.id, |job| {
                job.status = if paused { "paused" } else { "failed" }.into();
                job.downloaded_bytes = bytes;
                job.bytes_per_second = 0.0;
                job.error = Some(error);
            });
        }
        if let Ok(mut cancellations) = worker_state.cancellations.lock() {
            cancellations.remove(&worker_job.id);
        }
    });
    Ok(job)
}

const MARKER_LIMIT: u64 = 16 * 1024;
fn marker(job: &DownloadJob, group: &SplitGroup) -> Vec<u8> {
    let value = if let Some(recipe) = &group.image_recipe {
        json!({"version":2,"manifestSha256":job.sha256,"imageRecipe":recipe})
    } else {
        json!({"version":1,"manifestSha256":job.sha256})
    };
    value.to_string().into_bytes()
}
pub(super) fn image_marker(directory: &Path) -> Result<images::Recipe, String> {
    if !real_directory(&std::fs::symlink_metadata(directory).map_err(|e| e.to_string())?)
        || !real_directory(&std::fs::symlink_metadata(directory.parent().ok_or("Invalid image package folder")?).map_err(|e| e.to_string())?)
    {
        return Err("The image package is not in an ordinary directory.".into());
    }
    let bytes = read_marker(directory)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid image package marker")?;
    if value["version"] != 2 {
        return Err("Unsupported image package marker version.".into());
    }
    serde_json::from_value(value["imageRecipe"].clone()).map_err(|_| "Invalid image package manifest".into())
}
fn read_marker(directory: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    read_regular(&directory.join(MARKER))?
        .take(MARKER_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MARKER_LIMIT {
        return Err("The package marker exceeds its size limit.".into());
    }
    Ok(bytes)
}
pub(super) fn real_directory(metadata: &std::fs::Metadata) -> bool {
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return false;
        }
    }
    true
}
fn own_directory(directory: &Path, job: &DownloadJob, group: &SplitGroup, create: bool) -> Result<(), String> {
    if create {
        match std::fs::create_dir(directory) {
            Ok(()) => {
                use std::io::Write;
                let mut marker_file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(directory.join(MARKER))
                    .map_err(|e| e.to_string())?;
                marker_file
                    .write_all(&marker(job, group))
                    .and_then(|_| marker_file.sync_all())
                    .map_err(|e| e.to_string())?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    let metadata = std::fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
    if !real_directory(&metadata) {
        return Err("The split staging folder changed to an unsupported filesystem object".into());
    }
    if read_marker(directory)? != marker(job, group) {
        return Err("The split folder is not owned by this immutable download; its files were kept unchanged".into());
    }
    Ok(())
}

// Persisted paths are canonical absolute paths. Refuse a replaced parent or
// symlink/reparse ancestor rather than following it into a different folder.
fn checked_parent(job: &DownloadJob) -> Result<PathBuf, String> {
    let parent = published_dir(job)?
        .parent()
        .ok_or("Invalid split destination")?;
    if parent.canonicalize().map_err(|e| e.to_string())? != parent {
        return Err(
            "The split download folder changed or contains a link; its files were kept".into(),
        );
    }
    Ok(parent.to_path_buf())
}
pub(super) fn read_regular(path: &Path) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    let file = options
        .open(path)
        .map_err(|_| "Cannot read a regular, unlinked split download file")?;
    check_download_handle(&file)?;
    Ok(file)
}
pub(super) fn safe_fingerprint(path: &Path) -> Option<FileFingerprint> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return None;
    }
    let handle = read_regular(path).ok()?;
    check_partial_identity(path, download_file_identity(&handle).ok()?).ok()?;
    let metadata = handle.metadata().ok()?;
    Some(FileFingerprint {
        size: metadata.len(),
        modified_nanos: metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
    })
}

pub(super) fn published_matches_receipt(job: &DownloadJob, group: &SplitGroup) -> bool {
    let inspect = || -> Option<bool> {
        group.validate(job).ok()?;
        checked_parent(job).ok()?;
        let directory = published_dir(job).ok()?;
        own_directory(directory, job, group, false).ok()?;
        let receipt = Path::new(&job.destination).with_extension("gguf.source.json");
        let mut bytes = Vec::new();
        use std::io::Read;
        read_regular(&receipt)
            .ok()?
            .take(8193)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 8192 {
            return Some(false);
        }
        let receipt: Value = serde_json::from_slice(&bytes).ok()?;
        let fingerprints: Vec<_> = group
            .parts
            .iter()
            .map(|part| {
                let path = directory.join(group.filename(part).ok()?);
                safe_fingerprint(&path).filter(|current| current.size == part.size_bytes)
            })
            .collect();
        let digest = fingerprint_digest(&fingerprints)?;
        Some(
            fingerprints.iter().all(Option::is_some)
                && receipt["repo"] == job.repo
                && receipt["revision"] == job.revision
                && receipt["file"] == job.file
                && receipt["sha256"] == job.sha256
                && receipt["sizeBytes"] == job.total_bytes
                && receipt["verifiedPartsDigest"] == digest,
        )
    };
    inspect().unwrap_or(false)
}

pub(super) fn repairable_publication(job: &DownloadJob, group: &SplitGroup) -> bool {
    if published_matches_receipt(job, group) {
        return false;
    }
    let inspect = || -> Result<bool, String> {
        group.validate(job)?;
        checked_parent(job)?;
        let directory = published_dir(job)?;
        own_directory(directory, job, group, false)?;
        directory_files(directory, job, group)?;
        // Removal atomically unpublishes into its owned staging path. A
        // competing or unrecognized stage must never be replaced to do so.
        Ok(std::fs::symlink_metadata(staging_dir(job)?)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound))
    };
    inspect().unwrap_or(false)
}

// Feed a verified local copy to the ordinary partial-file verifier. Never
// share inodes between model packages or bypass hash/identity checks.
async fn reuse_local_component(
    source: &Path,
    destination: &Path,
    part: &Part,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let partial = partial_path(destination, &part.sha256);
    let _lock = PartialFileLock::acquire(&partial.with_extension("part.lock"))?;
    if partial.try_exists().map_err(|error| error.to_string())? {
        return Ok(());
    }
    let Ok(source) = read_regular(source) else {
        return Ok(());
    };
    if source.metadata().map(|meta| meta.len()).ok() != Some(part.size_bytes) {
        return Ok(());
    }
    let mut source = tokio::fs::File::from_std(source).take(part.size_bytes);
    let mut destination = tokio::fs::File::from_std(open_download_file(&partial, true, false)?);
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Image model download paused.".into());
        }
        let count = source
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        destination
            .write_all(&buffer[..count])
            .await
            .map_err(|error| error.to_string())?;
    }
    destination.sync_all().await.map_err(|error| error.to_string())
}

async fn verify_member(
    downloads: &Downloads,
    job_id: &str,
    path: &Path,
    part: &Part,
    split: Option<(usize, usize)>,
    image: Option<(&images::Recipe, usize)>,
    cancel: &AtomicBool,
    component: VerificationComponent,
    transferred: Option<((u64, u64), FileFingerprint)>,
) -> Result<(FileFingerprint, u64), String> {
    let handle = read_regular(path)?;
    let identity = download_file_identity(&handle)?;
    let before = FileFingerprint::read(path).ok_or("The saved split shard is unavailable")?;
    if before.size != part.size_bytes {
        return Err(
            "A saved split shard has an unexpected size; remove this download and retry".into(),
        );
    }
    if transferred.as_ref() != Some(&(identity, before.clone())) {
        let mut file = tokio::fs::File::from_std(handle);
        if hash_with_progress(downloads, job_id, &mut file, part.size_bytes, cancel, Some(component)).await? != part.sha256 {
            return Err("A saved component does not match its published SHA-256; remove this download and retry".into());
        }
    }
    check_partial_identity(path, identity)?;
    let header_bytes = if let Some((index, count)) = split {
        let header_path = path.to_path_buf();
        let header = tokio::task::spawn_blocking(move || crate::gguf::read(&header_path))
            .await
            .map_err(|e| e.to_string())??;
        header.validate_weight_span(part.size_bytes)?;
        if header.split_index != Some(index as u64) || header.split_count != Some(count as u64) {
            return Err("GGUF split.no/count do not match the complete numbered shard set".into());
        }
        header.header_bytes
    } else if let Some((recipe, index)) = image {
        let path = path.to_path_buf();
        let recipe = recipe.clone();
        tokio::task::spawn_blocking(move || images::verify_local(&path, &recipe, index))
            .await
            .map_err(|e| e.to_string())??
    } else {
        0
    };
    check_partial_identity(path, identity)?;
    if safe_fingerprint(path).as_ref() != Some(&before) {
        return Err("The split shard changed during verification".into());
    }
    Ok((before, header_bytes))
}

async fn run_group(
    downloads: &Downloads,
    client: &Client,
    job: &DownloadJob,
    group: &SplitGroup,
    cancel: &AtomicBool,
) -> Result<(), String> {
    run_group_inner(downloads, client, job, group, cancel, None).await
}
// The URL override exists only in tests. Production always constructs immutable
// huggingface.co /resolve/<revision>/<filename> URLs from the saved manifest.
async fn run_group_inner(
    downloads: &Downloads,
    client: &Client,
    job: &DownloadJob,
    group: &SplitGroup,
    cancel: &AtomicBool,
    fixture_origin: Option<&str>,
) -> Result<(), String> {
    #[cfg(not(test))]
    if fixture_origin.is_some() {
        return Err("A split model requires its immutable repository source".into());
    }
    group.validate(job)?;
    let parent = checked_parent(job)?;
    let _group_lock = PartialFileLock::acquire(&lock_path(job)?)?;
    let published = published_dir(job)?;
    let stage = staging_dir(job)?;
    let mut already_published = published.exists();
    if already_published && empty_owned_publication(job, group)? {
        // Model deletion removes all weights but intentionally preserves queue
        // lock/ownership files. Reuse those files without adopting or deleting
        // any unknown destination, and without exposing new partial weights.
        publish_directory(published, &stage)?;
        already_published = false;
    }
    let directory = if already_published { published } else { &stage };
    own_directory(directory, job, group, !already_published)?;
    // Never publish unknown files placed in an existing staging folder.
    directory_files(directory, job, group)?;
    let mut completed = 0u64;
    let mut header_bytes = 0u64;
    let mut verified = Vec::new();
    for (index, part) in group.parts.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Split download paused. Resume when ready".into());
        }
        if checked_parent(job)? != parent {
            return Err("The split download parent changed".into());
        }
        let path = directory.join(group.filename(part)?);
        let component = VerificationComponent {
            index: index + 1,
            count: group.parts.len(),
            file: part.file.clone(),
        };
        let mut transferred = None;
        if !path.try_exists().map_err(|e| e.to_string())? {
            if already_published {
                return Err("The published split model is incomplete. Its files were kept; move the damaged folder before downloading again".into());
            }
            let progress = TransferProgress {
                offset: completed,
                component: Some(component.clone()),
                #[cfg(test)]
                fixture_origin: fixture_origin.map(str::to_owned),
            };
            if let Some(recipe) = &group.image_recipe {
                if let Some(source) = images::reusable_component(job, recipe, index) {
                    reuse_local_component(&source, &path, part, cancel).await?;
                }
            }
            transferred = transfer_scoped(
                downloads,
                &job.id,
                client,
                &path,
                &job.repo,
                &part.file,
                &job.revision,
                None,
                part.size_bytes,
                &part.sha256,
                cancel,
                progress,
            )
            .await?;
        }
        let split = group.image_recipe.is_none().then_some((index, group.parts.len()));
        let (fingerprint, bytes) =
            verify_member(downloads, &job.id, &path, part, split, group.image_recipe.as_ref().map(|recipe| (recipe, index)), cancel, component, transferred).await?;
        header_bytes = header_bytes.saturating_add(bytes);
        if header_bytes > 512 * 1024 * 1024 {
            return Err("Split GGUF headers exceed the 512 MiB aggregate scan budget".into());
        }
        verified.push(Some(fingerprint));
        completed = completed
            .checked_add(part.size_bytes)
            .ok_or("Split model size overflow")?;
        update(downloads, &job.id, |job| job.downloaded_bytes = completed)?;
    }
    // Every receipt is part of the atomic directory publication, so a crash
    // cannot expose a complete set without its immutable source identity.
    save_receipt(directory, job, &verified).await?;
    let paths = directory_files(directory, job, group)?;
    for (part, expected) in group.parts.iter().zip(&verified) {
        if safe_fingerprint(&directory.join(group.filename(part)?)).as_ref() != expected.as_ref() {
            return Err("A split shard changed before publication; retry verification".into());
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Split download paused before publication".into());
    }
    checked_parent(job)?;
    own_directory(directory, job, group, false)?;
    if !already_published {
        // Old corrupt partials are queue-owned, but do not belong in the
        // published model. Reject unknown files; clean only verified candidates.
        for (path, identity) in paths {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with(".corrupt") {
                check_partial_identity(&path, identity)?;
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
            }
        }
        publish_directory(&stage, published)?;
    }
    let mut saved_group = group.clone();
    saved_group.verified = verified;
    downloads
        .groups
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), saved_group);
    update(downloads, &job.id, |job| {
        job.status = "completed".into();
        job.downloaded_bytes = job.total_bytes;
        job.bytes_per_second = 0.0;
        job.error = None;
    })
}

fn empty_owned_publication(job: &DownloadJob, group: &SplitGroup) -> Result<bool, String> {
    let directory = published_dir(job)?;
    for part in &group.parts {
        match std::fs::symlink_metadata(directory.join(group.filename(part)?)) {
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    own_directory(directory, job, group, false)?;
    directory_files(directory, job, group)?;
    Ok(true)
}

async fn save_receipt(directory: &Path, job: &DownloadJob, verified: &[Option<FileFingerprint>]) -> Result<(), String> {
    let path = directory
        .join(
            Path::new(&job.destination)
                .file_name()
                .ok_or("Invalid split filename")?,
        )
        .with_extension("gguf.source.json");
    if path.try_exists().map_err(|e| e.to_string())? {
        let handle = read_regular(&path)?;
        use std::io::Read;
        let mut bytes = Vec::new();
        handle
            .take(8193)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "The split source receipt is invalid; its files were kept")?;
        if value["repo"] != job.repo
            || value["file"] != job.file
            || value["revision"] != job.revision
            || value["sha256"] != job.sha256
            || value["sizeBytes"] != job.total_bytes
        {
            return Err("The split source receipt changed; its files were kept".into());
        }
        if job.marketplace_source_id.as_deref() == Some(images::SOURCE_ID)
            && value["verifiedPartsDigest"].as_str() != fingerprint_digest(verified).as_deref()
        {
            return Err("The image model receipt has changed. Remove the saved package and download it again.".into());
        }
        return Ok(());
    }
    let receipt = json!({"repo":job.repo,"file":job.file,"revision":job.revision,"sha256":job.sha256,"sizeBytes":job.total_bytes,"downloadedAt":chrono::Utc::now().to_rfc3339(),"source":"Hugging Face","marketplaceSourceId":job.marketplace_source_id.as_deref().unwrap_or("huggingface"),
        "verifiedPartsDigest": fingerprint_digest(verified)});
    let temporary = directory.join(RECEIPT_PART);
    let handle = open_download_file(&temporary, true, false)?;
    let identity = download_file_identity(&handle)?;
    let mut output = tokio::fs::File::from_std(handle);
    output.set_len(0).await.map_err(|e| e.to_string())?;
    output
        .write_all(&serde_json::to_vec(&receipt).map_err(|e| e.to_string())?)
        .await
        .map_err(|e| e.to_string())?;
    output.sync_all().await.map_err(|e| e.to_string())?;
    check_partial_identity(&temporary, identity)?;
    drop(output);
    publish_directory(&temporary, &path)
}

type OwnedFiles = Vec<(PathBuf, (u64, u64))>;
fn directory_files(
    directory: &Path,
    job: &DownloadJob,
    group: &SplitGroup,
) -> Result<OwnedFiles, String> {
    let receipt = Path::new(&job.destination)
        .with_extension("gguf.source.json")
        .file_name()
        .ok_or("Invalid split receipt")?
        .to_owned();
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let recognized = name == MARKER
            || name == RECEIPT_PART
            || name == receipt
            || group.parts.iter().any(|part| {
                let Ok(base) = group.filename(part) else {
                    return false;
                };
                let final_path = directory.join(&base);
                let partial = partial_path(&final_path, &part.sha256);
                name == std::ffi::OsStr::new(&base)
                    || Some(name.as_os_str()) == partial.file_name()
                    || Some(name.as_os_str()) == partial.with_extension("part.lock").file_name()
                    || name
                        .to_str()
                        .and_then(|name| {
                            name.strip_prefix(&format!(
                                "{}.",
                                partial.with_extension("").file_name()?.to_str()?
                            ))
                        })
                        .and_then(|name| name.strip_suffix(".corrupt"))
                        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
            });
        if !recognized {
            return Err("The split staging folder contains an unrelated file; its files were kept unchanged".into());
        }
        let path = entry.path();
        let handle = read_regular(&path)?;
        entries.push((path, download_file_identity(&handle)?));
    }
    Ok(entries)
}

pub(super) fn cleanup(
    job: &DownloadJob,
    group: &SplitGroup,
    progress: &impl Fn(RemovalProgress),
) -> Result<(), String> {
    group.validate(job)?;
    let expected_parent = published_dir(job)?
        .parent()
        .ok_or("Invalid split destination")?;
    if !expected_parent.try_exists().map_err(|e| e.to_string())? {
        progress(RemovalProgress {
            completed_files: 0,
            total_files: 0,
        });
        return Ok(());
    }
    let parent = checked_parent(job)?;
    let _lock = PartialFileLock::acquire(&lock_path(job)?)?;
    let stage = staging_dir(job)?;
    if !stage.try_exists().map_err(|e| e.to_string())? {
        progress(RemovalProgress {
            completed_files: 0,
            total_files: 0,
        });
        return Ok(());
    }
    own_directory(&stage, job, group, false)?;
    let mut files = directory_files(&stage, job, group)?;
    // Keep the ownership marker until all other files are removed. A retry
    // after an interrupted cleanup can still establish ownership.
    files.sort_by_key(|(path, _)| path.file_name() == Some(std::ffi::OsStr::new(MARKER)));
    let total_files = files.len();
    progress(RemovalProgress {
        completed_files: 0,
        total_files,
    });
    for (index, (path, identity)) in files.iter().enumerate() {
        if checked_parent(job)? != parent {
            return Err("The split staging parent changed during cleanup".into());
        }
        check_partial_identity(path, *identity)?;
        std::fs::remove_file(path).map_err(|e| format!("Cannot remove split partial: {e}"))?;
        progress(RemovalProgress {
            completed_files: index + 1,
            total_files,
        });
    }
    std::fs::remove_dir(stage).map_err(|e| e.to_string())?;
    Ok(())
}

/// Keep a verified package recoverable until the settings/catalogue transaction
/// commits. Once committed, cleanup errors leave an owned staging folder.
pub(super) struct StagedRemoval {
    job: DownloadJob,
    group: SplitGroup,
    published: PathBuf,
    stage: PathBuf,
    moved: bool,
    committed: bool,
    _lock: PartialFileLock,
}

impl StagedRemoval {
    pub(super) fn prepare(job: &DownloadJob, group: &SplitGroup) -> Result<Self, String> {
        group.validate(job)?;
        let published = published_dir(job)?.to_path_buf();
        let stage = staging_dir(job)?;
        let lock = PartialFileLock::acquire(&lock_path(job)?)?;
        checked_parent(job)?;
        own_directory(&published, job, group, false)?;
        directory_files(&published, job, group)?;
        if stage.try_exists().map_err(|error| error.to_string())? {
            return Err("An earlier model cleanup is incomplete. Remove it from Downloads before deleting this model.".into());
        }
        publish_directory(&published, &stage)?;
        Ok(Self { job: job.clone(), group: group.clone(), published, stage, moved: true, committed: false, _lock: lock })
    }

    pub(super) fn finish(mut self) -> Result<(), String> {
        self.committed = true;
        // cleanup obtains this same file lock; release ours after committing.
        let job = self.job.clone();
        let group = self.group.clone();
        drop(self);
        cleanup(&job, &group, &|_| {})
    }
}

impl Drop for StagedRemoval {
    fn drop(&mut self) {
        if self.moved && !self.committed {
            // Never replace a newly created destination while rolling back.
            if !self.published.exists() { let _ = publish_directory(&self.stage, &self.published); }
        }
    }
}

#[cfg(test)]
pub(super) fn remove_test_publication(job: &DownloadJob, group: &SplitGroup) -> Result<(), String> {
    group.validate(job)?;
    let published = published_dir(job)?;
    let stage = staging_dir(job)?;
    match std::fs::symlink_metadata(published) {
        Ok(_) => {
            let _lock = PartialFileLock::acquire(&lock_path(job)?)?;
            checked_parent(job)?;
            own_directory(published, job, group, false)?;
            directory_files(published, job, group)?;
            publish_directory(published, &stage)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    match std::fs::symlink_metadata(&stage) {
        Ok(metadata) if !real_directory(&metadata) => {
            Err("The image staging folder contains an unsupported filesystem object.".into())
        }
        Ok(_) => cleanup(job, group, &|_| {}),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn annotate(
    row: &Value,
    models: &[crate::library::LocalModel],
    directory: &Path,
    repo: &str,
) -> Option<(String, &'static str)> {
    let group = group_from_row(row).ok()?;
    let sha = row["sha256"].as_str()?;
    let size = total_size(&group.parts).ok()?;
    let file = row["name"].as_str()?;
    let revision = row["revision"].as_str()?;
    if sha != manifest_hash(repo, revision, &group.parts) {
        return None;
    }
    let destination = directory
        .join(repo.replace('/', "--"))
        .join(Path::new(file).parent()?)
        .join(format!("split-{sha}"))
        .join(basename(&group.parts[0]).ok()?);
    let complete_at = |path: &Path| {
        group.parts.iter().all(|part| {
            safe_fingerprint(&path.with_file_name(basename(part).unwrap_or("")))
                .is_some_and(|fp| fp.size == part.size_bytes)
        })
    };
    if group.parts.iter().any(|part| {
        std::fs::symlink_metadata(destination.with_file_name(basename(part).unwrap_or(""))).is_ok()
    }) {
        let receipt_path = destination.with_extension("gguf.source.json");
        let receipt = (|| -> Option<Value> {
            use std::io::Read;
            let input = read_regular(&receipt_path).ok()?;
            let mut bytes = Vec::new();
            input.take(8193).read_to_end(&mut bytes).ok()?;
            serde_json::from_slice(&bytes).ok()
        })();
        let valid = complete_at(&destination)
            && receipt.is_some_and(|value| {
                value["sha256"] == sha
                    && value["sizeBytes"] == size
                    && value["revision"] == revision
                    && value["repo"] == repo
            });
        return Some((
            if destination.try_exists().unwrap_or(false) {
                destination.to_string_lossy().into()
            } else {
                destination.parent()?.to_string_lossy().into()
            },
            if valid {
                "receipt"
            } else {
                "destination-conflict"
            },
        ));
    }
    models
        .iter()
        .find(|m| {
            m.split
                && m.size_bytes == size
                && m.download_sha256.as_deref() == Some(sha)
                && complete_at(Path::new(&m.path))
        })
        .map(|m| (m.path.clone(), "receipt"))
}

fn publish_directory(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(unix)]
    let result = {
        use std::os::unix::ffi::OsStrExt;
        let source = std::ffi::CString::new(source.as_os_str().as_bytes())
            .map_err(|_| "Invalid staging path")?;
        let destination = std::ffi::CString::new(destination.as_os_str().as_bytes())
            .map_err(|_| "Invalid published path")?;
        #[cfg(target_os = "macos")]
        let result =
            unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                destination.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        result == 0
    };
    #[cfg(windows)]
    let result = {
        use std::os::windows::ffi::OsStrExt;
        let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let destination: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(
                source.as_ptr(),
                destination.as_ptr(),
                windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH,
            ) != 0
        }
    };
    if !result {
        return Err(format!(
            "Cannot publish the complete split model without overwriting an existing folder: {}",
            std::io::Error::last_os_error()
        ));
    }
    #[cfg(unix)]
    std::fs::File::open(destination.parent().ok_or("Invalid split publish parent")?)
        .and_then(|parent| parent.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gguf(index: u16, count: u16) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend(4u64.to_le_bytes());
        fn string(bytes: &mut Vec<u8>, value: &str) {
            bytes.extend((value.len() as u64).to_le_bytes());
            bytes.extend(value.as_bytes());
        }
        string(&mut bytes, "general.architecture");
        bytes.extend(8u32.to_le_bytes());
        string(&mut bytes, "llama");
        string(&mut bytes, "llama.block_count");
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        string(&mut bytes, "split.no");
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(index.to_le_bytes());
        string(&mut bytes, "split.count");
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        bytes
    }
    struct Fixture {
        root: PathBuf,
        queue: Arc<Downloads>,
        job: DownloadJob,
        group: SplitGroup,
        data: Vec<Vec<u8>>,
    }
    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("hstudio-split-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("models/owner--model/subfolder")).unwrap();
            let root = root.canonicalize().unwrap();
            let data = vec![gguf(0, 2), gguf(1, 2)];
            let parts: Vec<_> = data
                .iter()
                .enumerate()
                .map(|(index, bytes)| Part {
                    file: format!("subfolder/model-{:05}-of-00002.gguf", index + 1),
                    size_bytes: bytes.len() as u64,
                    sha256: format!("{:x}", Sha256::digest(bytes)),
                })
                .collect();
            let sha = manifest_hash("owner/model", &"a".repeat(40), &parts);
            let job = DownloadJob {
                id: uuid::Uuid::new_v4().to_string(),
                repo: "owner/model".into(),
                file: parts[0].file.clone(),
                revision: "a".repeat(40),
                source_url: None,
                marketplace_source_id: Some("huggingface".into()),
                destination: root
                    .join("models/owner--model/subfolder")
                    .join(format!("split-{sha}"))
                    .join(basename(&parts[0]).unwrap())
                    .to_string_lossy()
                    .into(),
                status: "paused".into(),
                downloaded_bytes: 0,
                total_bytes: total_size(&parts).unwrap(),
                bytes_per_second: 0.0,
                component: None,
                verification: None,
                sha256: sha,
                error: None,
            };
            let group = SplitGroup {
                parts,
                verified: vec![None; 2],
                image_recipe: None,
            };
            let queue = Arc::new(Downloads::load(&root.join("data")).unwrap());
            queue
                .jobs
                .lock()
                .unwrap()
                .insert(job.id.clone(), job.clone());
            queue
                .groups
                .lock()
                .unwrap()
                .insert(job.id.clone(), group.clone());
            queue.persist().unwrap();
            Self {
                root,
                queue,
                job,
                group,
                data,
            }
        }
        fn stage(&self) -> PathBuf {
            let path = staging_dir(&self.job).unwrap();
            own_directory(&path, &self.job, &self.group, true).unwrap();
            path
        }
        fn seed_all(&self) -> PathBuf {
            let stage = self.stage();
            for (part, bytes) in self.group.parts.iter().zip(&self.data) {
                std::fs::write(stage.join(basename(part).unwrap()), bytes).unwrap();
            }
            stage
        }
        fn row(&self) -> Value {
            json!({"name":self.job.file,"sizeBytes":self.job.total_bytes,"sha256":self.job.sha256,"revision":self.job.revision,"splitFiles":self.group.parts,"splitCount":2})
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    async fn fixture_server(
        data: Vec<Vec<u8>>,
        requests: Arc<Mutex<Vec<String>>>,
        pause_second: bool,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let data = data.clone();
                let requests = requests.clone();
                tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    while !bytes.ends_with(b"\r\n\r\n") {
                        bytes.push(stream.read_u8().await.unwrap());
                        assert!(bytes.len() < 8192);
                    }
                    let text = String::from_utf8(bytes).unwrap();
                    let index = usize::from(text.lines().next().unwrap().contains("-00002-of-"));
                    requests.lock().unwrap().push(text.clone());
                    let start = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("range: bytes=")
                                .map(str::to_owned)
                        })
                        .map(|range| range.strip_suffix('-').unwrap().parse::<usize>().unwrap())
                        .unwrap_or(0);
                    let body = &data[index];
                    let code = if start > 0 {
                        "206 Partial Content"
                    } else {
                        "200 OK"
                    };
                    let range = if start > 0 {
                        format!(
                            "Content-Range: bytes {start}-{}/{}\r\n",
                            body.len() - 1,
                            body.len()
                        )
                    } else {
                        String::new()
                    };
                    let header = format!(
                        "HTTP/1.1 {code}\r\nContent-Length: {}\r\n{range}Connection: close\r\n\r\n",
                        body.len() - start
                    );
                    if stream.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    if pause_second && index == 1 {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    let _ = stream.write_all(&body[start..]).await;
                });
            }
        });
        (format!("http://{address}"), task)
    }
    #[test]
    fn catalog_collapses_only_complete_hashed_numbered_sets_and_pins_identity() {
        let fixture = Fixture::new();
        let rows:Vec<_>=fixture.group.parts.iter().map(|part|json!({"name":part.file,"sizeBytes":part.size_bytes,"sha256":part.sha256,"revision":fixture.job.revision,"isAuxiliary":true,"compatibilityError":null,"unsupportedReason":"individual shard"})).collect();
        let grouped = catalog(rows.clone(), &fixture.job.repo, &fixture.job.revision);
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0]["splitCount"], 2);
        assert_eq!(grouped[0]["sizeBytes"], fixture.job.total_bytes);
        assert_eq!(grouped[0]["sha256"], fixture.job.sha256);
        assert_eq!(grouped[0]["isAuxiliary"], false);
        assert!(grouped[0]["unsupportedReason"].is_null());
        assert_ne!(
            catalog(rows.clone(), &fixture.job.repo, &"b".repeat(40))[0]["sha256"],
            fixture.job.sha256
        );
        for invalid in [
            vec![rows[1].clone()],
            vec![rows[0].clone(), rows[0].clone()],
            vec![
                rows[0].clone(),
                json!({"name":rows[1]["name"],"sizeBytes":10,"sha256":null}),
            ],
        ] {
            assert!(
                catalog(invalid, &fixture.job.repo, &fixture.job.revision)[0]["unsupportedReason"]
                    .is_string()
            );
        }
        let mut changed = fixture.group.clone();
        changed.parts[1].sha256 = "e".repeat(64);
        assert!(changed.validate(&fixture.job).is_err());
        assert!(split_name("../x-00001-of-00002.gguf").is_some());
        let mut changed = fixture.group.clone();
        changed.parts[0].file = "../x-00001-of-00002.gguf".into();
        assert!(validate_parts(&changed.parts).is_err());
        assert!(split_name("model-00001-of-99999.gguf").is_none());
    }
    #[tokio::test]
    async fn complete_set_downloads_once_resumes_member_range_and_publishes_atomically() {
        let fixture = Fixture::new();
        let stage = fixture.stage();
        let first = &fixture.group.parts[0];
        let partial = partial_path(&stage.join(basename(first).unwrap()), &first.sha256);
        std::fs::write(&partial, &fixture.data[0][..41]).unwrap();
        let settings = crate::settings::Settings {
            model_directories: vec![fixture.root.join("models").to_string_lossy().into()],
            ..Default::default()
        };
        assert!(crate::library::scan(&settings).models.is_empty());
        let requests = Arc::new(Mutex::new(vec![]));
        let (origin, server) = fixture_server(fixture.data.clone(), requests.clone(), false).await;
        run_group_inner(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
            Some(&origin),
        )
        .await
        .unwrap();
        server.abort();
        assert!(!stage.exists());
        assert!(Path::new(&fixture.job.destination).is_file());
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert!(requests[0].contains("range: bytes=41-"));
            assert!(requests.iter().all(|request| request.contains(&format!("/resolve/{}/", fixture.job.revision))));
        }
        assert_eq!(
            fixture.queue.jobs.lock().unwrap()[&fixture.job.id].status,
            "completed"
        );
        let scanned = crate::library::scan(&settings);
        assert_eq!(scanned.models.len(), 1);
        assert!(scanned.models[0].split);
        assert_eq!(scanned.models[0].size_bytes, fixture.job.total_bytes);
        assert_eq!(
            scanned.models[0].download_sha256.as_deref(),
            Some(fixture.job.sha256.as_str())
        );
        assert!(annotate(
            &fixture.row(),
            &scanned.models,
            &fixture.root.join("models"),
            &fixture.job.repo
        )
        .is_some());
        let restored = Downloads::load(&fixture.root.join("data")).unwrap();
        assert_eq!(
            restored.jobs.lock().unwrap()[&fixture.job.id].status,
            "completed"
        );
        let published = Path::new(&fixture.job.destination).to_path_buf();
        remove(fixture.queue.clone(), fixture.job.id.clone(), |_| {})
            .await
            .unwrap();
        assert!(published.is_file());
        assert!(fixture.queue.groups.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn pause_keeps_one_group_and_restart_restores_partial_progress_without_network() {
        let fixture = Fixture::new();
        let requests = Arc::new(Mutex::new(vec![]));
        let (origin, server) = fixture_server(fixture.data.clone(), requests.clone(), true).await;
        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = cancel.clone();
        let observed = requests.clone();
        let interrupter = tokio::spawn(async move {
            while observed.lock().unwrap().len() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            trigger.store(true, Ordering::Release);
        });
        let result = run_group_inner(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &cancel,
            Some(&origin),
        )
        .await;
        interrupter.await.unwrap();
        server.abort();
        assert!(result.unwrap_err().contains("paused"));
        assert!(!Path::new(&fixture.job.destination).exists());
        let length = fixture.data[0].len() as u64;
        assert_eq!(fixture.group.progress(&fixture.job), length);
        update(&fixture.queue, &fixture.job.id, |job| {
            job.status = "downloading".into()
        })
        .unwrap();
        fixture.queue.persist().unwrap();
        let restored = Arc::new(Downloads::load(&fixture.root.join("data")).unwrap());
        assert_eq!(restored.jobs.lock().unwrap().len(), 1);
        assert_eq!(restored.groups.lock().unwrap().len(), 1);
        assert_eq!(
            restored.jobs.lock().unwrap()[&fixture.job.id].status,
            "paused"
        );
        assert_eq!(
            restored.jobs.lock().unwrap()[&fixture.job.id].downloaded_bytes,
            length
        );
        assert!(restored.cancellations.lock().unwrap().is_empty());
        // Existing verified first shard does not generate a second request.
        let observed = Arc::new(Mutex::new(vec![]));
        let (origin, server) = fixture_server(fixture.data.clone(), observed.clone(), false).await;
        run_group_inner(
            &restored,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
            Some(&origin),
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(observed.lock().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn corrupt_member_or_wrong_split_metadata_cannot_publish_and_cleanup_reports_every_owned_file(
    ) {
        for bad_metadata in [false, true] {
            let mut fixture = Fixture::new();
            if bad_metadata {
                fixture.data[1] = gguf(0, 2);
                fixture.group.parts[1].sha256 = format!("{:x}", Sha256::digest(&fixture.data[1]));
                fixture.job.sha256 = manifest_hash(
                    &fixture.job.repo,
                    &fixture.job.revision,
                    &fixture.group.parts,
                );
                let parent = published_dir(&fixture.job)
                    .unwrap()
                    .parent()
                    .unwrap()
                    .to_path_buf();
                fixture.job.destination = parent
                    .join(format!("split-{}", fixture.job.sha256))
                    .join(basename(&fixture.group.parts[0]).unwrap())
                    .to_string_lossy()
                    .into();
                fixture
                    .queue
                    .jobs
                    .lock()
                    .unwrap()
                    .insert(fixture.job.id.clone(), fixture.job.clone());
                fixture
                    .queue
                    .groups
                    .lock()
                    .unwrap()
                    .insert(fixture.job.id.clone(), fixture.group.clone());
            }
            let stage = fixture.seed_all();
            if !bad_metadata {
                std::fs::write(
                    stage.join(basename(&fixture.group.parts[1]).unwrap()),
                    vec![b'x'; fixture.data[1].len()],
                )
                .unwrap();
            }
            let error = run_group(
                &fixture.queue,
                &Client::new(),
                &fixture.job,
                &fixture.group,
                &AtomicBool::new(false),
            )
            .await
            .unwrap_err();
            assert!(
                error.contains(if bad_metadata {
                    "split.no/count"
                } else {
                    "SHA-256"
                }),
                "{error}"
            );
            assert!(!Path::new(&fixture.job.destination).exists());
            update(&fixture.queue, &fixture.job.id, |job| {
                job.status = "failed".into()
            })
            .unwrap();
            let events = Arc::new(Mutex::new(vec![]));
            let recorded = events.clone();
            remove(
                fixture.queue.clone(),
                fixture.job.id.clone(),
                move |event| {
                    recorded
                        .lock()
                        .unwrap()
                        .push((event.completed_files, event.total_files))
                },
            )
            .await
            .unwrap();
            assert!(!stage.exists());
            assert_eq!(events.lock().unwrap().last(), Some(&(3, 3)));
            assert!(fixture.queue.groups.lock().unwrap().is_empty());
        }
    }
    #[tokio::test]
    async fn marker_unknown_file_and_global_lock_are_not_adopted_or_removed() {
        let fixture = Fixture::new();
        let stage = fixture.seed_all();
        let note = stage.join("personal-note.txt");
        std::fs::write(&note, b"keep").unwrap();
        let error = run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap_err();
        assert!(error.contains("unrelated"));
        assert!(cleanup(&fixture.job, &fixture.group, &|_| {}).is_err());
        assert!(!Path::new(&fixture.job.destination).exists());
        assert!(note.exists());
        assert!(stage
            .join(basename(&fixture.group.parts[0]).unwrap())
            .is_file());
        std::fs::remove_file(&note).unwrap();
        let lock = PartialFileLock::acquire(&lock_path(&fixture.job).unwrap()).unwrap();
        assert!(cleanup(&fixture.job, &fixture.group, &|_| {})
            .unwrap_err()
            .contains("locked"));
        drop(lock);
        std::fs::remove_file(stage.join(MARKER)).unwrap();
        assert!(run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false)
        )
        .await
        .is_err());
        assert!(cleanup(&fixture.job, &fixture.group, &|_| {}).is_err());
        assert!(stage.exists());
    }
    #[test]
    fn atomic_publish_never_replaces_even_an_empty_existing_directory() {
        let fixture = Fixture::new();
        let stage = fixture.seed_all();
        let destination = published_dir(&fixture.job).unwrap();
        std::fs::create_dir(destination).unwrap();
        assert!(publish_directory(&stage, destination).is_err());
        assert!(stage.is_dir());
        assert_eq!(std::fs::read_dir(destination).unwrap().count(), 0);
    }
    #[cfg(unix)]
    #[test]
    fn linked_members_and_replaced_parent_cannot_be_followed_or_cleaned() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let stage = fixture.seed_all();
        let protected = fixture.root.join("protected");
        std::fs::write(&protected, b"keep").unwrap();
        let member = stage.join(basename(&fixture.group.parts[1]).unwrap());
        std::fs::remove_file(&member).unwrap();
        for hard in [false, true] {
            if hard {
                std::fs::hard_link(&protected, &member).unwrap();
            } else {
                symlink(&protected, &member).unwrap();
            }
            assert!(cleanup(&fixture.job, &fixture.group, &|_| {}).is_err());
            assert_eq!(std::fs::read(&protected).unwrap(), b"keep");
            std::fs::remove_file(&member).unwrap();
        }
        let parent = published_dir(&fixture.job).unwrap().parent().unwrap();
        let moved = parent.with_file_name("moved");
        std::fs::rename(parent, &moved).unwrap();
        symlink(&moved, parent).unwrap();
        assert!(checked_parent(&fixture.job).is_err());
        assert!(cleanup(&fixture.job, &fixture.group, &|_| {}).is_err());
        assert!(moved.exists());
    }
    #[tokio::test]
    async fn same_group_retry_reuses_history_and_active_limit_does_not_spawn_another_job() {
        let fixture = Fixture::new();
        fixture.seed_all();
        let mut active = fixture.job.clone();
        active.status = "downloading".into();
        fixture
            .queue
            .jobs
            .lock()
            .unwrap()
            .insert(active.id.clone(), active);
        assert!(register(
            fixture.queue.clone(),
            Client::new(),
            fixture.job.clone(),
            fixture.group.clone(),
            true
        )
        .await
        .unwrap_err()
        .contains("already downloading"));
        fixture
            .queue
            .jobs
            .lock()
            .unwrap()
            .get_mut(&fixture.job.id)
            .unwrap()
            .status = "paused".into();
        for index in 0..2 {
            let mut other = fixture.job.clone();
            other.id = uuid::Uuid::new_v4().to_string();
            other.destination = fixture
                .root
                .join(format!("other-{index}.gguf"))
                .to_string_lossy()
                .into();
            other.status = "downloading".into();
            fixture
                .queue
                .jobs
                .lock()
                .unwrap()
                .insert(other.id.clone(), other);
        }
        assert!(register(
            fixture.queue.clone(),
            Client::new(),
            fixture.job.clone(),
            fixture.group.clone(),
            true
        )
        .await
        .unwrap_err()
        .contains("two active"));
        fixture
            .queue
            .jobs
            .lock()
            .unwrap()
            .retain(|id, _| id == &fixture.job.id);
        let job = register(
            fixture.queue.clone(),
            Client::new(),
            fixture.job.clone(),
            fixture.group.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(job.id, fixture.job.id);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if fixture.queue.cancellations.lock().unwrap().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(fixture.queue.jobs.lock().unwrap().len(), 1);
        assert_eq!(
            fixture.queue.jobs.lock().unwrap()[&fixture.job.id].status,
            "completed"
        );
    }
    #[tokio::test]
    async fn interrupted_receipt_write_is_replaced_atomically_before_set_publication() {
        let fixture = Fixture::new();
        let stage = fixture.seed_all();
        std::fs::write(stage.join(RECEIPT_PART), b"interrupted json").unwrap();
        run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
        let destination = published_dir(&fixture.job).unwrap();
        assert!(!destination.join(RECEIPT_PART).exists());
        let receipt: Value = serde_json::from_slice(
            &std::fs::read(Path::new(&fixture.job.destination).with_extension("gguf.source.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["sha256"], fixture.job.sha256);
    }
    #[tokio::test]
    async fn published_but_uncheckpointed_set_reverifies_locally_and_missing_shard_is_not_downloaded(
    ) {
        let fixture = Fixture::new();
        let stage = fixture.seed_all();
        save_receipt(&stage, &fixture.job, &[]).await.unwrap();
        publish_directory(&stage, published_dir(&fixture.job).unwrap()).unwrap();
        let mut interrupted = fixture.job.clone();
        interrupted.status = "verifying".into();
        restore_job(&fixture.group, &mut interrupted);
        assert_eq!(interrupted.status, "paused");
        assert_eq!(interrupted.downloaded_bytes, fixture.job.total_bytes);
        run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
        let second = published_dir(&fixture.job)
            .unwrap()
            .join(basename(&fixture.group.parts[1]).unwrap());
        std::fs::remove_file(&second).unwrap();
        let restored = Downloads::load(&fixture.root.join("data")).unwrap();
        assert_eq!(
            restored.jobs.lock().unwrap()[&fixture.job.id].status,
            "paused"
        );
        assert!(annotate(
            &fixture.row(),
            &[],
            &fixture.root.join("models"),
            &fixture.job.repo
        )
        .is_some_and(|(_, kind)| kind == "destination-conflict"));
        assert!(run_group(
            &restored,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false)
        )
        .await
        .unwrap_err()
        .contains("incomplete"));
        assert!(!second.exists());
        std::fs::write(&second, &fixture.data[1]).unwrap();
        std::fs::remove_file(&fixture.job.destination).unwrap();
        assert!(annotate(
            &fixture.row(),
            &[],
            &fixture.root.join("models"),
            &fixture.job.repo
        )
        .is_some_and(|(path, kind)| kind == "destination-conflict" && Path::new(&path).is_dir()));
        assert!(run_group(
            &restored,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false)
        )
        .await
        .unwrap_err()
        .contains("incomplete"));
        assert!(second.exists());
        assert!(!Path::new(&fixture.job.destination).exists());
    }
    #[tokio::test]
    #[ignore = "Downloads and removes a pinned 26.7 MB upstream split GGUF set; requires live Hugging Face access"]
    async fn live_pinned_upstream_split_set_uses_the_production_queue_and_all_public_hashes() {
        let fixture = Fixture::new();
        fixture.queue.jobs.lock().unwrap().clear();
        fixture.queue.groups.lock().unwrap().clear();
        fixture.queue.persist().unwrap();
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap();
        let repo = "ggml-org/models";
        let revision = "499bc8821c6b12b4e53c5bffcb21ec206f212d81";
        let file = "tinyllamas/split/stories15M-q8_0-00001-of-00003.gguf";
        let metadata = repository(&client, repo, Some(revision)).await.unwrap();
        let row = metadata["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == file)
            .unwrap();
        assert_eq!(row["splitCount"], 3);
        assert_eq!(row["sizeBytes"], 26_671_680u64);
        assert!(row["sizeBytes"].as_u64().unwrap() <= 32 * 1024 * 1024);
        let job = start(
            fixture.queue.clone(),
            client.clone(),
            fixture.root.join("models"),
            repo.into(),
            file.into(),
            revision.into(),
            vec![],
            StartOptions::default(),
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                let state = fixture.queue.jobs.lock().unwrap()[&job.id].clone();
                if state.status == "completed" && !fixture.queue.cancellations.lock().unwrap().contains_key(&job.id) {
                    break;
                }
                assert_ne!(
                    state.status,
                    "failed",
                    "{}",
                    state.error.unwrap_or_default()
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        let settings = crate::settings::Settings {
            model_directories: vec![fixture.root.join("models").to_string_lossy().into()],
            ..Default::default()
        };
        let scanned = crate::library::scan(&settings);
        assert_eq!(scanned.models.len(), 1);
        assert!(scanned.models[0].split);
        assert_eq!(scanned.models[0].size_bytes, job.total_bytes);
        assert!(
            scanned.models[0].error.is_none(),
            "{:?}",
            scanned.models[0].error
        );
        let inspected = inspect_repository_file(&client, repo, file, revision)
            .await
            .unwrap();
        assert!(inspected["tensorDataBytes"]
            .as_u64()
            .is_some_and(|value| value > 0));
        assert!(inspected["tensorFootprintComplete"].as_bool().unwrap());
        let restored = Downloads::load(&fixture.root.join("data")).unwrap();
        assert_eq!(restored.jobs.lock().unwrap()[&job.id].status, "completed");
    }
    #[tokio::test]
    async fn model_deleted_from_the_library_can_be_downloaded_again_in_the_same_group() {
        let fixture = Fixture::new();
        fixture.seed_all();
        run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
        let settings = crate::settings::Settings {
            model_directories: vec![fixture.root.join("models").to_string_lossy().into()],
            ..Default::default()
        };
        let model = crate::library::scan(&settings).models.remove(0);
        let deletion =
            crate::library::StagedDeletion::prepare(&model, model.size_bytes, &model.modified_at)
                .unwrap();
        assert!(deletion.finish().is_empty());
        assert!(crate::library::scan(&settings).models.is_empty());
        assert!(empty_owned_publication(&fixture.job, &fixture.group).unwrap());
        assert!(annotate(
            &fixture.row(),
            &[],
            &fixture.root.join("models"),
            &fixture.job.repo
        )
        .is_none());
        let observed = Arc::new(Mutex::new(vec![]));
        let (origin, server) = fixture_server(fixture.data.clone(), observed.clone(), false).await;
        run_group_inner(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
            Some(&origin),
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(observed.lock().unwrap().len(), 2);
        assert_eq!(crate::library::scan(&settings).models.len(), 1);
        assert_eq!(fixture.queue.jobs.lock().unwrap().len(), 1);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn completed_read_only_members_and_receipts_can_be_reverified_without_write_access() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = Fixture::new();
        fixture.seed_all();
        run_group(
            &fixture.queue,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
        for entry in std::fs::read_dir(published_dir(&fixture.job).unwrap()).unwrap() {
            let path = entry.unwrap().path();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o444)).unwrap();
        }
        let restored = Downloads::load(&fixture.root.join("data")).unwrap();
        assert_eq!(
            restored.jobs.lock().unwrap()[&fixture.job.id].status,
            "completed"
        );
        run_group(
            &restored,
            &Client::new(),
            &fixture.job,
            &fixture.group,
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    }
    #[test]
    fn restart_missing_manifest_and_missing_members_never_report_downloaded() {
        let fixture = Fixture::new();
        fixture.seed_all();
        let mut row = fixture.row();
        row["splitFiles"].as_array_mut().unwrap().remove(1);
        assert!(group_from_row(&row).is_err());
        let journal = fixture.root.join("data/downloads.json");
        let mut saved: Value = serde_json::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
        saved["jobs"][0].as_object_mut().unwrap().remove("group");
        std::fs::write(&journal, saved.to_string()).unwrap();
        let restored = Downloads::load(&fixture.root.join("data")).unwrap();
        assert!(restored
            .restore_warning
            .as_deref()
            .unwrap()
            .contains("missing its manifest"));
        assert!(restored.jobs.lock().unwrap().is_empty());
        assert!(staging_dir(&fixture.job).unwrap().exists());
    }
}

#[cfg(test)]
pub(super) fn audit_stage_image_fixture(
    root: &Path,
    recipe: &images::Recipe,
    fixture: &Path,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root.join("data")).map_err(|error| error.to_string())?;
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    create_safe_parent(&root, &root.join(images::ROOT_DIR))?;
    let job = recipe.job(&root);
    let group = recipe.group();
    let stage = staging_dir(&job)?;
    own_directory(&stage, &job, &group, true)?;
    std::fs::copy(fixture, stage.join(group.filename(&group.parts[0])?)).map_err(|error| error.to_string())?;
    Ok(stage)
}

#[cfg(test)]
pub(super) async fn audit_publish_image_fixture(
    root: &Path,
    recipe: &images::Recipe,
    fixture: &Path,
) -> Result<(), String> {
    let stage = audit_stage_image_fixture(root, recipe, fixture)?;
    let job = recipe.job(&root.canonicalize().map_err(|error| error.to_string())?);
    let group = recipe.group();
    let member = stage.join(group.filename(&group.parts[0])?);
    save_receipt(&stage, &job, &[safe_fingerprint(&member)]).await?;
    publish_directory(&stage, published_dir(&job)?)
}
