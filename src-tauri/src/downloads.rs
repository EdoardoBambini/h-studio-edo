use futures_util::StreamExt;
use reqwest::{header, Client};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJob {
    pub id: String,
    pub repo: String,
    pub file: String,
    pub revision: String,
    #[serde(rename = "path")]
    pub destination: String,
    #[serde(rename = "state")]
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub bytes_per_second: f64,
    pub sha256: String,
    pub error: Option<String>,
}
pub struct Downloads {
    pub file_gate: tokio::sync::Mutex<()>,
    pub jobs: Mutex<HashMap<String, DownloadJob>>,
    pub cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    journal: Option<PathBuf>,
    journal_gate: Mutex<Option<Instant>>,
    verified_files: Mutex<HashMap<String, FileFingerprint>>,
    closing: AtomicBool,
    ready: AtomicBool,
    pub restore_warning: Option<String>,
}
impl Default for Downloads {
    fn default() -> Self {
        Self {
            file_gate: tokio::sync::Mutex::new(()),
            jobs: Mutex::new(HashMap::new()),
            cancellations: Mutex::new(HashMap::new()),
            journal: None,
            journal_gate: Mutex::new(None),
            verified_files: Mutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
            ready: AtomicBool::new(true),
            restore_warning: None,
        }
    }
}

const MAX_JOBS: usize = 256;
const MAX_JOURNAL_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileFingerprint {
    size: u64,
    modified_nanos: u128,
}

impl FileFingerprint {
    fn read(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self {
            size: metadata.len(),
            modified_nanos: metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JournalEntry {
    job: DownloadJob,
    verified_file: Option<FileFingerprint>,
}

#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32,
    jobs: Vec<JournalEntry>,
}

impl Downloads {
    pub fn pending(data_directory: &Path) -> Self {
        Self {
            journal: Some(data_directory.join("downloads.json")),
            ready: AtomicBool::new(false),
            ..Self::default()
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn restore_into(&self, loaded: Self) -> Result<(), String> {
        if self.is_ready() || self.journal != loaded.journal {
            return Err("Download history initialization is invalid".into());
        }
        *self.jobs.lock().map_err(lock_err)? = loaded.jobs.into_inner().map_err(lock_err)?;
        *self.verified_files.lock().map_err(lock_err)? =
            loaded.verified_files.into_inner().map_err(lock_err)?;
        *self.journal_gate.lock().map_err(lock_err)? =
            loaded.journal_gate.into_inner().map_err(lock_err)?;
        self.ready.store(true, Ordering::Release);
        Ok(())
    }

    fn require_ready(&self) -> Result<(), String> {
        if self.is_ready() {
            Ok(())
        } else {
            Err("Download history is still being restored. Wait before starting a download".into())
        }
    }

    /// Restores the queue locally. Opening the app never starts network traffic
    /// or silently resumes downloads interrupted by a previous process exit.
    pub fn load(data_directory: &Path) -> Result<Self, String> {
        let path = data_directory.join("downloads.json");
        let mut downloads = Self {
            journal: Some(path.clone()),
            ..Self::default()
        };
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(downloads),
            Err(error) => return Err(format!("Cannot read download history: {error}")),
        };
        let bytes = if metadata.file_type().is_file() && metadata.len() <= MAX_JOURNAL_BYTES {
            use std::io::Read;
            let mut bytes = Vec::new();
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let file = options
                .open(&path)
                .map_err(|e| format!("Cannot open download history: {e}"))?;
            if !file.metadata().map_err(|e| e.to_string())?.is_file() {
                return Err(
                    "Download history changed to an unsupported file while opening it".into(),
                );
            }
            file.take(MAX_JOURNAL_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Cannot read download history: {e}"))?;
            bytes
        } else {
            Vec::new()
        };
        let restored = (|| -> Result<(), String> {
            if !metadata.file_type().is_file() {
                return Err(
                    "Download history must be a regular file, not a link or special file".into(),
                );
            }
            if metadata.len() > MAX_JOURNAL_BYTES || bytes.len() as u64 > MAX_JOURNAL_BYTES {
                return Err("Download history exceeds the 2 MiB limit".into());
            }
            let journal: Journal = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Download history is invalid: {e}"))?;
            if journal.version != 1 || journal.jobs.len() > MAX_JOBS {
                return Err(
                    "Download history has an unsupported format or too many entries".into(),
                );
            }
            for entry in journal.jobs {
                let mut job = entry.job;
                validate_job(&job)?;
                job.bytes_per_second = 0.0;
                let destination = Path::new(&job.destination);
                let current = FileFingerprint::read(destination);
                let completed_matches = current.as_ref().is_some_and(|fingerprint| {
                    fingerprint.size == job.total_bytes
                        && entry.verified_file.as_ref() == Some(fingerprint)
                });
                if completed_matches {
                    job.status = "completed".into();
                    job.downloaded_bytes = job.total_bytes;
                    job.error = None;
                    downloads
                        .verified_files
                        .lock()
                        .map_err(lock_err)?
                        .insert(job.id.clone(), current.unwrap());
                } else {
                    let partial = partial_path(destination, &job.sha256);
                    let length = std::fs::metadata(&partial)
                        .ok()
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                        .unwrap_or(0);
                    job.downloaded_bytes = length.min(job.total_bytes);
                    if current
                        .as_ref()
                        .is_some_and(|file| file.size == job.total_bytes)
                    {
                        job.downloaded_bytes = job.total_bytes;
                        if job.status != "failed" {
                            job.status = "paused".into();
                            job.error = Some("The downloaded file needs verification. Resume to check it without downloading again".into());
                        }
                    } else if destination.exists() {
                        job.status = "failed".into();
                        job.error = Some("The destination has changed since verification. The existing file will not be overwritten".into());
                    } else if job.status == "completed" {
                        job.status = "paused".into();
                        job.error = Some("The downloaded file is no longer available. Resume to download it again".into());
                    } else if active(&job.status) {
                        job.status = "paused".into();
                        job.error = Some(
                            "Download interrupted when the app closed. Resume when ready".into(),
                        );
                    }
                    if length > job.total_bytes {
                        job.status = "failed".into();
                        job.error = Some("The partial file is larger than expected. Resume will quarantine it safely before a fresh retry".into());
                    }
                }
                let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
                if jobs.insert(job.id.clone(), job).is_some() {
                    return Err("Download history contains duplicate job identifiers".into());
                }
            }
            Ok(())
        })();
        if let Err(error) = restored {
            let quarantine =
                data_directory.join(format!("downloads-invalid-{}.json", uuid::Uuid::new_v4()));
            std::fs::rename(&path, &quarantine)
                .map_err(|e| format!("{error}. Cannot preserve the invalid history: {e}"))?;
            downloads.jobs.lock().map_err(lock_err)?.clear();
            downloads.verified_files.lock().map_err(lock_err)?.clear();
            downloads.restore_warning = Some(format!(
                "{error}. The history was preserved at {}; partial model files were kept",
                quarantine.display()
            ));
        }
        downloads.persist()?;
        Ok(downloads)
    }

    pub fn persist(&self) -> Result<(), String> {
        self.require_ready()?;
        self.checkpoint(true)
    }

    fn checkpoint(&self, force: bool) -> Result<(), String> {
        let Some(path) = &self.journal else {
            return Ok(());
        };
        let mut last = self.journal_gate.lock().map_err(lock_err)?;
        if !force && last.is_some_and(|time| time.elapsed() < Duration::from_secs(2)) {
            return Ok(());
        }
        let jobs = self.jobs.lock().map_err(lock_err)?;
        let verified = self.verified_files.lock().map_err(lock_err)?;
        let mut entries: Vec<_> = jobs
            .values()
            .map(|job| JournalEntry {
                job: job.clone(),
                verified_file: verified.get(&job.id).cloned(),
            })
            .collect();
        entries.sort_by(|a, b| a.job.id.cmp(&b.job.id));
        let bytes = serde_json::to_vec(&Journal {
            version: 1,
            jobs: entries,
        })
        .map_err(|e| e.to_string())?;
        drop(verified);
        drop(jobs);
        if bytes.len() as u64 > MAX_JOURNAL_BYTES {
            return Err("Download history exceeds the 2 MiB limit".into());
        }
        let parent = path
            .parent()
            .ok_or("Download history folder is unavailable")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temporary = parent.join(format!(".downloads-{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> Result<(), String> {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|e| e.to_string())?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            // std::fs::rename replaces the destination atomically on supported
            // desktop platforms, including MoveFileExW(REPLACE_EXISTING).
            std::fs::rename(&temporary, path).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            std::fs::File::open(parent)
                .and_then(|folder| folder.sync_all())
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result.map_err(|e| format!("Cannot save download progress: {e}"))?;
        *last = Some(Instant::now());
        Ok(())
    }

    pub fn active_count(&self) -> Result<usize, String> {
        Ok(self
            .jobs
            .lock()
            .map_err(lock_err)?
            .values()
            .filter(|job| active(&job.status))
            .count())
    }

    pub fn cancel_close(&self) {
        self.closing.store(false, Ordering::Release);
    }

    pub async fn pause(&self, id: &str) -> Result<(), String> {
        self.require_ready()?;
        {
            let cancellations = self.cancellations.lock().map_err(lock_err)?;
            cancellations
                .get(id)
                .ok_or("Download is not running")?
                .store(true, Ordering::Release);
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while self
            .cancellations
            .lock()
            .map_err(lock_err)?
            .contains_key(id)
        {
            if Instant::now() >= deadline {
                return Err("The download is still pausing. Wait a moment before resuming".into());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        self.persist()
    }

    pub async fn prepare_close(&self) -> Result<(), String> {
        self.closing.store(true, Ordering::Release);
        if !self.is_ready() {
            return Ok(());
        }
        // Wait for a registration already in progress. The closing flag is
        // rechecked under this gate, so a pending metadata fetch cannot start
        // a worker after the last checkpoint.
        let registration = self.file_gate.lock().await;
        for flag in self.cancellations.lock().map_err(lock_err)?.values() {
            flag.store(true, Ordering::Release);
        }
        drop(registration);
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.cancellations.lock().map_err(lock_err)?.is_empty() {
            if Instant::now() >= deadline {
                self.closing.store(false, Ordering::Release);
                return Err(
                    "Downloads are still pausing. Wait a moment and try closing again".into(),
                );
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        self.persist()
            .inspect_err(|_| self.closing.store(false, Ordering::Release))
    }
}

fn partial_path(destination: &Path, expected: &str) -> PathBuf {
    destination.with_extension(format!("gguf.{}.part", &expected[..16]))
}

fn validate_job(job: &DownloadJob) -> Result<(), String> {
    validate_repo(&job.repo)?;
    validate_file(&job.file)?;
    if uuid::Uuid::parse_str(&job.id).is_err()
        || job.revision.len() != 40
        || !job.revision.bytes().all(|c| c.is_ascii_hexdigit())
        || job.sha256.len() != 64
        || !job.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        || job.total_bytes == 0
        || job.destination.len() > 8192
        || !Path::new(&job.destination).is_absolute()
        || ![
            "queued",
            "downloading",
            "verifying",
            "paused",
            "failed",
            "completed",
        ]
        .contains(&job.status.as_str())
    {
        return Err("Download history contains an invalid entry".into());
    }
    Ok(())
}
fn lock_err<T>(_: std::sync::PoisonError<T>) -> String {
    "Download state is unavailable".into()
}

pub fn validate_repo(repo: &str) -> Result<(), String> {
    let pieces: Vec<_> = repo.split('/').collect();
    if pieces.len() != 2
        || pieces.iter().any(|s| {
            s.is_empty()
                || s.len() > 96
                || s.starts_with('.')
                || s.chars()
                    .any(|c| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
        })
    {
        return Err("Use a Hugging Face repository in owner/name format".into());
    }
    Ok(())
}
pub fn validate_file(file: &str) -> Result<(), String> {
    if file.len() > 512
        || file.contains(['\\', '\0', '\n', '\r'])
        || Path::new(file)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || !file.to_lowercase().ends_with(".gguf")
    {
        return Err("Select a valid GGUF file path from the repository".into());
    }
    // Catalog downloads use portable filenames. In particular, a colon is an
    // NTFS alternate data stream separator, and reserved device names are not
    // ordinary files even when followed by a .gguf extension.
    for component in file.split('/') {
        let base = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let device = matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.chars().count() == 1
                    && suffix
                        .chars()
                        .next()
                        .is_some_and(|c| matches!(c, '1'..='9' | '¹' | '²' | '³'))
            })
        });
        if component.is_empty()
            || component.len() > 255
            || component.ends_with([' ', '.'])
            || device
            || component
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return Err("This model filename is not supported on all desktop platforms. Choose a GGUF file without reserved Windows names or characters".into());
        }
    }
    Ok(())
}

const SEARCH_PAGE_SIZE: &str = "24";

fn search_url(query: &str, cursor: Option<&str>) -> Result<url::Url, String> {
    let mut url = url::Url::parse("https://huggingface.co/api/models").unwrap();
    let expected = [
        ("search", query),
        ("filter", "gguf"),
        ("limit", SEARCH_PAGE_SIZE),
        ("sort", "downloads"),
        ("direction", "-1"),
    ];
    if let Some(cursor) = cursor {
        if cursor.len() > 8192 {
            return Err("The catalog pagination cursor is invalid".into());
        }
        url = url::Url::parse(cursor).map_err(|_| "The catalog pagination cursor is invalid")?;
        // The cursor is a Hub-provided next-page URL, never an arbitrary fetch target.
        if url.scheme() != "https"
            || url.host_str() != Some("huggingface.co")
            || url.port_or_known_default() != Some(443)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/api/models"
            || url.fragment().is_some()
        {
            return Err("The catalog pagination cursor is invalid".into());
        }
        let pairs: Vec<_> = url.query_pairs().collect();
        if pairs.len() != expected.len() + 1
            || expected.iter().any(|(key, value)| {
                pairs.iter().filter(|(k, v)| k == key && v == value).count() != 1
            })
            || pairs
                .iter()
                .filter(|(k, v)| k == "cursor" && !v.is_empty())
                .count()
                != 1
        {
            return Err("The catalog pagination cursor does not match this search".into());
        }
    } else {
        url.query_pairs_mut().extend_pairs(expected);
    }
    Ok(url)
}

fn next_search_page(link: Option<&str>, query: &str) -> Result<Option<String>, String> {
    let Some(link) = link else { return Ok(None) };
    for item in link.split(',') {
        let mut parts = item.trim().split(';');
        let address = parts.next().unwrap_or_default().trim();
        if !parts.any(|part| part.trim() == "rel=\"next\"" || part.trim() == "rel=next") {
            continue;
        }
        let address = address
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .ok_or("The catalog returned an invalid pagination link")?;
        return search_url(query, Some(address)).map(|url| Some(url.to_string()));
    }
    Ok(None)
}

pub async fn search(client: &Client, query: &str, cursor: Option<&str>) -> Result<Value, String> {
    if query.trim().len() > 200 {
        return Err("Search query is too long".into());
    }
    let query = query.trim();
    let url = search_url(query, cursor)?;
    let r = client
        .get(url)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    let next = next_search_page(
        r.headers().get(header::LINK).and_then(|v| v.to_str().ok()),
        query,
    )?;
    let data: Vec<Value> = r.json().await.map_err(|e| e.to_string())?;
    let models = data.into_iter().map(|m|json!({"id":m["id"],"downloads":m["downloads"].as_u64().unwrap_or(0),"likes":m["likes"].as_u64().unwrap_or(0),"lastModified":m["lastModified"],"tags":m["tags"].as_array().cloned().unwrap_or_default(),"private":m["private"],"gated":m["gated"]})).collect::<Vec<_>>();
    Ok(json!({"models":models,"nextCursor":next}))
}
pub async fn repository(
    client: &Client,
    repo: &str,
    revision: Option<&str>,
) -> Result<Value, String> {
    validate_repo(repo)?;
    let mut url = url::Url::parse("https://huggingface.co/api/models/").unwrap();
    {
        let mut seg = url.path_segments_mut().map_err(|_| "Invalid API URL")?;
        seg.pop_if_empty();
        for p in repo.split('/') {
            seg.push(p);
        }
        if let Some(rev) = revision {
            seg.push("revision");
            seg.push(rev);
        }
    }
    let r = client
        .get(url)
        .query(&[("blobs", "true")])
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let m: Value = r
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let revision = m["sha"]
        .as_str()
        .ok_or("Repository response has no immutable revision")?;
    let files=m["siblings"].as_array().ok_or("Repository response has no file list")?.iter().filter_map(|f|{
        let name=f["rfilename"].as_str()?; if !name.to_lowercase().ends_with(".gguf") {return None;}
        let split=crate::library::is_split_gguf(name);
        let auxiliary=["mmproj","dflash","draft","mtp-only","projector"].iter().any(|s|name.to_lowercase().contains(s));
        Some(json!({"name":name,"sizeBytes":f["lfs"]["size"].as_u64().or(f["size"].as_u64()),"sha256":f["lfs"]["sha256"],"revision":revision,"isAuxiliary":auxiliary||split,"unsupportedReason":if split{Some("Import a complete split GGUF folder; individual shard downloads are disabled")}else{None}}))
    }).collect::<Vec<_>>();
    Ok(
        json!({"repo":repo,"revision":revision,"files":files,"license":m["cardData"]["license"],"gated":m["gated"]}),
    )
}

const MAX_INSPECTION_BYTES: u64 = 32 * 1024 * 1024;

fn validate_inspection_range(
    status: reqwest::StatusCode,
    content_range: Option<&str>,
    content_length: Option<u64>,
    start: u64,
    end: u64,
    total: u64,
) -> Result<u64, String> {
    if start > end || end >= total || end >= MAX_INSPECTION_BYTES {
        return Err("The requested GGUF header range is invalid".into());
    }
    if status != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!(
            "Header inspection requires HTTP 206 partial content; HTTP {status} was rejected without reading the model body"
        ));
    }
    let expected = format!("bytes {start}-{end}/{total}");
    if content_range != Some(expected.as_str()) {
        return Err("The server returned an unexpected GGUF header range".into());
    }
    let length = end
        .checked_sub(start)
        .and_then(|n| n.checked_add(1))
        .filter(|length| *length <= MAX_INSPECTION_BYTES)
        .ok_or("The requested GGUF header range is invalid")?;
    if content_length.is_some_and(|value| value != length) {
        return Err("The server returned an unexpected GGUF header length".into());
    }
    Ok(length)
}

struct HeaderScratch(Option<PathBuf>);
impl Drop for HeaderScratch {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn inspect_header(client: &Client, url: url::Url, total: u64) -> Result<Value, String> {
    if total < 24 {
        return Err("The file is too small to contain a GGUF header".into());
    }
    // The guard is declared before the open file so its cleanup also works on
    // Windows, which does not permit unlinking a file that is still open.
    let mut cleanup = HeaderScratch(None);
    let path =
        std::env::temp_dir().join(format!("llama-deck-header-{}.part", uuid::Uuid::new_v4()));
    let mut options = tokio::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut output = options.open(&path).await.map_err(|e| e.to_string())?;
    cleanup.0 = Some(path.clone());
    let cap = total.min(MAX_INSPECTION_BYTES);
    let mut received = 0u64;
    let mut target = cap.min(1024 * 1024);
    loop {
        let end = target - 1;
        let response = client
            .get(url.clone())
            .header(header::RANGE, format!("bytes={received}-{end}"))
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| format!("GGUF header request failed: {e}"))?;
        let length = validate_inspection_range(
            response.status(),
            response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            response.content_length(),
            received,
            end,
            total,
        )?;
        let mut segment_bytes = 0u64;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            segment_bytes = segment_bytes
                .checked_add(chunk.len() as u64)
                .ok_or("GGUF header size overflow")?;
            if segment_bytes > length {
                return Err("The server exceeded the bounded GGUF header range".into());
            }
            output.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        if segment_bytes != length {
            return Err("The GGUF header response was truncated".into());
        }
        received = target;
        output.flush().await.map_err(|e| e.to_string())?;
        let header = path.clone();
        match tokio::task::spawn_blocking(move || crate::gguf::read(&header))
            .await
            .map_err(|e| e.to_string())?
        {
            Ok(metadata) => {
                return serde_json::to_value(metadata.memory_metadata).map_err(|e| e.to_string())
            }
            Err(error) => {
                let truncated = error == "Truncated GGUF header"
                    || error.contains("failed to fill whole buffer")
                    || error.contains("unexpected end of file");
                if !truncated {
                    return Err(format!("Cannot inspect this GGUF header: {error}"));
                }
                if received >= cap {
                    return Err("The GGUF header could not be read within the 32 MiB inspection limit; memory guidance remains incomplete".into());
                }
                target = (target * 2).min(cap);
            }
        }
    }
}

/// Read a bounded header prefix for one immutable Hub file. This does not start
/// a model download, validate its full SHA-256, allocate tensors or load weights.
pub async fn inspect_repository_file(
    client: &Client,
    repo: &str,
    file: &str,
    revision: &str,
) -> Result<Value, String> {
    validate_repo(repo)?;
    validate_file(file)?;
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Header inspection requires the immutable catalog revision".into());
    }
    if crate::library::is_split_gguf(file) {
        return Err(
            "Inspect a complete downloaded split model instead of an individual shard".into(),
        );
    }
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        let metadata = repository(client, repo, Some(revision)).await?;
        let total = metadata["files"]
            .as_array()
            .and_then(|files| files.iter().find(|info| info["name"] == file))
            .and_then(|info| info["sizeBytes"].as_u64())
            .ok_or("The pinned repository file has no published size")?;
        let mut url = url::Url::parse("https://huggingface.co/").unwrap();
        {
            let mut parts = url
                .path_segments_mut()
                .map_err(|_| "Invalid inspection URL")?;
            parts.pop_if_empty();
            parts.extend(repo.split('/'));
            parts.push("resolve").push(revision);
            parts.extend(file.split('/'));
        }
        inspect_header(client, url, total).await
    })
    .await
    .map_err(|_| {
        "GGUF header inspection timed out; memory guidance remains incomplete".to_string()
    })?
}

fn update(downloads: &Downloads, id: &str, f: impl FnOnce(&mut DownloadJob)) -> Result<(), String> {
    let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
    let mut changed_state = false;
    if let Some(job) = jobs.get_mut(id) {
        let previous = job.status.clone();
        f(job);
        changed_state = previous != job.status;
        if changed_state && job.status == "completed" {
            if let Some(fingerprint) = FileFingerprint::read(Path::new(&job.destination)) {
                downloads
                    .verified_files
                    .lock()
                    .map_err(lock_err)?
                    .insert(id.into(), fingerprint);
            }
        }
    }
    drop(jobs);
    downloads.checkpoint(changed_state)
}
pub async fn start(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
    local_models: Vec<crate::library::LocalModel>,
) -> Result<DownloadJob, String> {
    start_inner(
        downloads,
        client,
        directory,
        repo,
        file,
        revision,
        local_models,
        None,
    )
    .await
}

pub async fn resume(
    downloads: Arc<Downloads>,
    client: Client,
    id: String,
    local_models: Vec<crate::library::LocalModel>,
) -> Result<DownloadJob, String> {
    downloads.require_ready()?;
    let job = downloads
        .jobs
        .lock()
        .map_err(lock_err)?
        .get(&id)
        .cloned()
        .ok_or("Download no longer exists")?;
    if active(&job.status) {
        return Err("This download is already running or still pausing".into());
    }
    let suffix = Path::new(&job.repo.replace('/', "--")).join(&job.file);
    let mut directory = PathBuf::from(&job.destination);
    for _ in suffix.components() {
        directory.pop();
    }
    if directory.join(suffix) != Path::new(&job.destination) {
        return Err("The saved download destination is invalid".into());
    }
    if Path::new(&job.destination).exists() {
        return resume_existing(downloads, job).await;
    }
    start_inner(
        downloads,
        client,
        directory,
        job.repo.clone(),
        job.file.clone(),
        job.revision.clone(),
        local_models,
        Some(job),
    )
    .await
}

async fn resume_existing(
    downloads: Arc<Downloads>,
    mut job: DownloadJob,
) -> Result<DownloadJob, String> {
    validate_job(&job)?;
    let _registration = downloads.file_gate.lock().await;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing. Downloads will remain paused".into());
    }
    if downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .contains_key(&job.id)
    {
        return Err("This download is still finishing its previous operation".into());
    }
    let fingerprint = FileFingerprint::read(Path::new(&job.destination))
        .ok_or("The downloaded file is unavailable")?;
    if fingerprint.size != job.total_bytes {
        return Err("The destination size does not match the pinned download. The existing file was kept unchanged".into());
    }
    let previous = job.clone();
    job.status = "verifying".into();
    job.downloaded_bytes = job.total_bytes;
    job.bytes_per_second = 0.0;
    job.error = None;
    {
        let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
        if jobs.values().filter(|job| active(&job.status)).count() >= 2 {
            return Err("Wait for one of the two active downloads to finish".into());
        }
        jobs.insert(job.id.clone(), job.clone());
    }
    if let Err(error) = downloads.persist() {
        downloads
            .jobs
            .lock()
            .map_err(lock_err)?
            .insert(previous.id.clone(), previous);
        return Err(error);
    }
    let cancellation = Arc::new(AtomicBool::new(false));
    downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), cancellation.clone());
    spawn_worker(downloads.clone(), None, job.clone(), cancellation);
    Ok(job)
}

#[allow(clippy::too_many_arguments)]
async fn start_inner(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
    local_models: Vec<crate::library::LocalModel>,
    retry: Option<DownloadJob>,
) -> Result<DownloadJob, String> {
    downloads.require_ready()?;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing. Downloads will remain paused".into());
    }
    validate_repo(&repo)?;
    validate_file(&file)?;
    if crate::library::is_split_gguf(&file) {
        return Err("Split GGUF downloads are not supported in this version. Download all shards externally, then scan their complete folder".into());
    }
    if revision.len() != 40 || !revision.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Download must use the immutable revision returned by the catalog".into());
    }
    let metadata = repository(&client, &repo, Some(&revision)).await?;
    let info = metadata["files"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["name"] == file))
        .ok_or("File was not found in that repository revision")?;
    let total = info["sizeBytes"]
        .as_u64()
        .ok_or("The repository did not provide the file size")?;
    let expected = info["sha256"]
        .as_str()
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or("A published SHA-256 is required for verified GGUF downloads")?
        .to_lowercase();
    if retry
        .as_ref()
        .is_some_and(|job| job.total_bytes != total || job.sha256 != expected)
    {
        return Err("The pinned file metadata has changed. The saved partial was kept; start a new catalog download to inspect the change".into());
    }
    // Serialize registration with model deletion. Recheck presence after the
    // network lookup so a deletion/rollback cannot race a new destination.
    let _files = downloads.file_gate.lock().await;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing. Downloads will remain paused".into());
    }
    if let Some((path, _)) = crate::library::local_download_match(
        &local_models,
        &directory,
        &repo,
        &file,
        total,
        &expected,
    ) {
        return Err(format!(
            "This model file is already available locally: {path}"
        ));
    }
    let destination = directory.join(repo.replace('/', "--")).join(&file);
    if destination.exists() {
        return Err("The destination already exists; it will not be overwritten".into());
    }
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|e| e.to_string())?;
    let destination_parent = destination.parent().ok_or("Invalid download folder")?;
    tokio::fs::create_dir_all(destination_parent)
        .await
        .map_err(|e| e.to_string())?;
    ensure_hard_link_support(destination_parent)?;
    let partial = partial_path(&destination, &expected);
    let partial_bytes = tokio::fs::metadata(&partial)
        .await
        .map(|m| m.len())
        .unwrap_or(0)
        .min(total);
    let previous = {
        let jobs = downloads.jobs.lock().map_err(lock_err)?;
        retry.or_else(|| {
            jobs.values()
                .find(|job| {
                    Path::new(&job.destination) == destination
                        && job.repo == repo
                        && job.file == file
                        && job.revision == revision
                        && job.sha256 == expected
                })
                .cloned()
        })
    };
    let job = DownloadJob {
        id: previous
            .as_ref()
            .map(|job| job.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        repo: repo.clone(),
        file: file.clone(),
        revision: revision.clone(),
        destination: destination.to_string_lossy().to_string(),
        status: "queued".into(),
        downloaded_bytes: partial_bytes,
        total_bytes: total,
        bytes_per_second: 0.0,
        sha256: expected.clone(),
        error: None,
    };
    let cancellation = Arc::new(AtomicBool::new(false));
    if downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .contains_key(&job.id)
    {
        return Err("This download is still finishing its previous operation".into());
    }
    {
        let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
        if jobs
            .values()
            .any(|j| j.destination == job.destination && active(&j.status))
        {
            return Err("This model is already downloading".into());
        }
        if jobs.values().filter(|j| active(&j.status)).count() >= 2 {
            return Err("Wait for one of the two active downloads to finish".into());
        }
        if !jobs.contains_key(&job.id) && jobs.len() >= MAX_JOBS {
            // Keep pending jobs and remove one old terminal record instead of
            // allowing unbounded history growth in the app-data journal.
            let removable = jobs
                .values()
                .find(|j| j.status == "completed")
                .map(|j| j.id.clone());
            if let Some(id) = removable {
                jobs.remove(&id);
            } else {
                return Err(
                    "Download history is full; finish an existing download before adding another"
                        .into(),
                );
            }
        }
        let reserved = reserved_bytes(&jobs);
        let required = total
            .saturating_sub(partial_bytes)
            .saturating_add(reserved)
            .saturating_add(SPACE_MARGIN);
        let free = fs2::available_space(&directory)
            .map_err(|e| format!("Cannot determine free disk space: {e}"))?;
        if free < required {
            return Err(format!("Insufficient disk space: {:.1} GiB available, {:.1} GiB required including other downloads and a 2 GiB reserve",free as f64/1073741824.0,required as f64/1073741824.0));
        }
        jobs.insert(job.id.clone(), job.clone());
    }
    downloads
        .verified_files
        .lock()
        .map_err(lock_err)?
        .remove(&job.id);
    if let Err(error) = downloads.persist() {
        let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
        if let Some(previous) = previous {
            jobs.insert(previous.id.clone(), previous);
        } else {
            jobs.remove(&job.id);
        }
        return Err(error);
    }
    downloads
        .cancellations
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), cancellation.clone());
    spawn_worker(downloads.clone(), Some(client), job.clone(), cancellation);
    Ok(job)
}

fn spawn_worker(
    state: Arc<Downloads>,
    client: Option<Client>,
    job: DownloadJob,
    cancellation: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let id = job.id.clone();
        let destination = Path::new(&job.destination);
        let result = if let Some(client) = &client {
            transfer(
                &state,
                &id,
                client,
                destination,
                &job.repo,
                &job.file,
                &job.revision,
                job.total_bytes,
                &job.sha256,
                &cancellation,
            )
            .await
        } else {
            verify_existing(&state, &job, &cancellation).await
        };
        if let Err(error) = result {
            let progress_path = if client.is_some() {
                partial_path(destination, &job.sha256)
            } else {
                destination.to_path_buf()
            };
            let persisted_bytes = std::fs::metadata(progress_path)
                .ok()
                .map(|metadata| metadata.len().min(job.total_bytes))
                .unwrap_or(0);
            let checkpoint = update(&state, &id, |job| {
                job.status = if cancellation.load(Ordering::Acquire) {
                    "paused"
                } else {
                    "failed"
                }
                .into();
                job.error = Some(error);
                job.downloaded_bytes = persisted_bytes;
                job.bytes_per_second = 0.0;
            });
            if let Err(error) = checkpoint {
                if let Ok(mut jobs) = state.jobs.lock() {
                    if let Some(job) = jobs.get_mut(&id) {
                        job.error = Some(format!(
                            "{}. {error}",
                            job.error.as_deref().unwrap_or("Download paused")
                        ));
                    }
                }
            }
        }
        if let Ok(mut cancellations) = state.cancellations.lock() {
            cancellations.remove(&id);
        }
    });
}

async fn verify_existing(
    downloads: &Downloads,
    job: &DownloadJob,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let destination = Path::new(&job.destination);
    let before = FileFingerprint::read(destination).ok_or("The downloaded file is unavailable")?;
    if before.size != job.total_bytes {
        return Err("The existing file has an unexpected size and was kept unchanged".into());
    }
    let mut input = tokio::fs::File::open(destination)
        .await
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Verification paused. Resume when ready".into());
        }
        let length = input.read(&mut buffer).await.map_err(|e| e.to_string())?;
        if length == 0 {
            break;
        }
        hash.update(&buffer[..length]);
    }
    if format!("{:x}", hash.finalize()) != job.sha256
        || FileFingerprint::read(destination).as_ref() != Some(&before)
    {
        return Err("The existing file does not match the pinned SHA-256 or changed during verification. It was kept unchanged".into());
    }
    write_receipt(
        destination,
        &job.repo,
        &job.file,
        &job.revision,
        &job.sha256,
        job.total_bytes,
    )
    .await;
    update(downloads, &job.id, |job| {
        job.status = "completed".into();
        job.downloaded_bytes = job.total_bytes;
        job.error = None;
        job.bytes_per_second = 0.0;
    })
}

struct PartialFileLock(std::fs::File);

impl PartialFileLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .map_err(|e| e.to_string())?;
        fs2::FileExt::try_lock_exclusive(&file)
            .map_err(|_| "This partial file is locked by another app instance")?;
        Ok(Self(file))
    }
}

impl Drop for PartialFileLock {
    fn drop(&mut self) {
        // Closing one descriptor need not release a lock if a duplicated or
        // briefly inherited descriptor is still alive. Release it explicitly.
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

#[allow(clippy::too_many_arguments)]
async fn transfer(
    downloads: &Downloads,
    id: &str,
    client: &Client,
    destination: &Path,
    repo: &str,
    file: &str,
    revision: &str,
    total: u64,
    expected: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    tokio::fs::create_dir_all(destination.parent().ok_or("Invalid destination")?)
        .await
        .map_err(|e| e.to_string())?;
    // Pin partial files to their immutable content hash prefix. The complete
    // published SHA-256 is always verified before promotion.
    let partial = partial_path(destination, expected);
    // Windows byte-range locks also deny I/O through other handles in this
    // process. Lock a persistent sidecar, leaving data handles free to stream
    // and hash; never delete the sidecar and risk locking different inodes.
    let lock_path = partial.with_extension("part.lock");
    let partial_lock = PartialFileLock::acquire(&lock_path)?;
    let mut position = tokio::fs::metadata(&partial)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if position > total {
        let quarantined = quarantine_partial(&partial).await?;
        drop(partial_lock);
        return Err(format!(
            "The oversized partial file was quarantined as {}. Retry will start a fresh download",
            quarantined.display()
        ));
    }
    let mut url = url::Url::parse("https://huggingface.co/").unwrap();
    {
        let mut seg = url
            .path_segments_mut()
            .map_err(|_| "Invalid download URL")?;
        seg.pop_if_empty();
        for p in repo.split('/') {
            seg.push(p);
        }
        seg.push("resolve");
        seg.push(revision);
        for p in file.split('/') {
            seg.push(p);
        }
    }
    let started = Instant::now();
    let initial = position;
    let mut last_space_check = Instant::now();
    if position < total {
        let mut request = client.get(url);
        if position > 0 {
            request = request.header(header::RANGE, format!("bytes={position}-"));
        }
        let response = tokio::select! {
            result = request.send() => result.map_err(|e| format!("Download failed; retry to resume: {e}"))?,
            _ = cancelled(cancel) => return Err("Download paused".into()),
        };
        if position > 0 {
            if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                let content_range = response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if !content_range.starts_with(&format!("bytes {position}-")) {
                    return Err("Server returned an invalid resume range".into());
                }
            } else if response.status().is_success() {
                position = 0;
            } else {
                return Err(format!("Download HTTP {}", response.status()));
            }
        } else if !response.status().is_success() {
            return Err(format!("Download HTTP {}", response.status()));
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.create(true).write(true);
        if position > 0 {
            options.append(true);
        } else {
            options.truncate(true);
        }
        let mut output = options.open(&partial).await.map_err(|e| e.to_string())?;
        let mut stream = response.bytes_stream();
        update(downloads, id, |j| {
            j.status = "downloading".into();
            j.downloaded_bytes = position;
        })?;
        loop {
            let chunk = tokio::select! {
                next = stream.next() => next,
                _ = cancelled(cancel) => {
                    output.sync_data().await.map_err(|e| e.to_string())?;
                    return Err("Download paused. Resume when ready".into());
                }
            };
            let Some(chunk) = chunk else { break };
            let chunk =
                chunk.map_err(|e| format!("Connection interrupted; retry to resume: {e}"))?;
            position = position
                .checked_add(chunk.len() as u64)
                .ok_or("Download size overflow")?;
            if position > total {
                return Err("Download exceeds its published size".into());
            }
            if last_space_check.elapsed().as_secs() >= 2 {
                let reserved = downloads
                    .jobs
                    .lock()
                    .map_err(lock_err)
                    .map(|jobs| reserved_bytes(&jobs))?;
                let free = fs2::available_space(destination.parent().ok_or("Invalid destination")?)
                    .map_err(|e| e.to_string())?;
                if free < reserved.saturating_add(SPACE_MARGIN) {
                    output.sync_data().await.map_err(|e| e.to_string())?;
                    return Err("Disk reserve became too low. Download paused before filling the disk; free space and retry to resume".into());
                }
                last_space_check = Instant::now();
            }
            output
                .write_all(&chunk)
                .await
                .map_err(|e| format!("Cannot write model: {e}"))?;
            update(downloads, id, |j| {
                j.downloaded_bytes = position;
                j.bytes_per_second = position.saturating_sub(initial) as f64
                    / started.elapsed().as_secs_f64().max(0.01);
            })?;
        }
        output.sync_all().await.map_err(|e| e.to_string())?;
    }
    if position != total {
        return Err(format!(
            "Incomplete download ({position}/{total} bytes); retry to resume"
        ));
    }
    update(downloads, id, |j| {
        j.status = "verifying".into();
        j.bytes_per_second = 0.0;
    })?;
    let mut input = tokio::fs::File::open(&partial)
        .await
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Verification paused; retry to resume".into());
        }
        let n = input.read(&mut buffer).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let actual = format!("{:x}", hash.finalize());
    drop(input);
    if actual != expected {
        let quarantined = quarantine_partial(&partial).await?;
        drop(partial_lock);
        return Err(format!("SHA-256 verification failed. The corrupt partial was quarantined as {}. Retry will start a fresh download",quarantined.display()));
    }
    if destination.exists() {
        return Err(
            "Destination appeared during download; verified partial retained, no file overwritten"
                .into(),
        );
    }
    tokio::fs::hard_link(&partial, destination)
        .await
        .map_err(|e| {
            format!("Cannot promote verified model without overwriting existing files: {e}")
        })?;
    tokio::fs::remove_file(&partial)
        .await
        .map_err(|e| format!("Model verified and saved; cannot remove partial link: {e}"))?;
    drop(partial_lock);
    write_receipt(destination, repo, file, revision, expected, total).await;
    update(downloads, id, |j| {
        j.status = "completed".into();
        j.downloaded_bytes = total;
        j.bytes_per_second = 0.0;
        j.error = None;
    })?;
    Ok(())
}

async fn write_receipt(
    destination: &Path,
    repo: &str,
    file: &str,
    revision: &str,
    expected: &str,
    total: u64,
) {
    let receipt = json!({"repo":repo,"file":file,"revision":revision,"sha256":expected,"sizeBytes":total,"downloadedAt":chrono::Utc::now().to_rfc3339(),"source":"Hugging Face"});
    if let Ok(mut receipt_file) = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination.with_extension("gguf.source.json"))
        .await
    {
        if let Ok(bytes) = serde_json::to_vec_pretty(&receipt) {
            let _ = receipt_file.write_all(&bytes).await;
            let _ = receipt_file.sync_all().await;
        }
    }
}

async fn cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn quarantine_partial(partial: &Path) -> Result<PathBuf, String> {
    let quarantine = partial.with_extension(format!("{}.corrupt", uuid::Uuid::new_v4()));
    // Both paths are in the same selected model folder. A fresh UUID avoids
    // replacing another quarantine, and the published GGUF is never touched.
    tokio::fs::rename(partial,&quarantine).await.map_err(|e|format!("Cannot quarantine the invalid partial file: {e}. Check the download folder permissions before retrying"))?;
    Ok(quarantine)
}

const SPACE_MARGIN: u64 = 2 * 1024 * 1024 * 1024;

fn ensure_hard_link_support(directory: &Path) -> Result<(), String> {
    let id = uuid::Uuid::new_v4();
    let source = directory.join(format!(".llama-deck-link-probe-{id}.tmp"));
    let target = directory.join(format!(".llama-deck-link-probe-{id}.link"));
    let file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&source)
        .map_err(|e| format!("Cannot write to the selected download folder: {e}"))?;
    drop(file);
    let linked = std::fs::hard_link(&source, &target);
    // Remove only paths this probe actually created. In particular, a failed
    // hard_link must never remove a pre-existing target, even on collision.
    let remove_target = if linked.is_ok() {
        std::fs::remove_file(&target)
    } else {
        Ok(())
    };
    let remove_source = std::fs::remove_file(&source);
    if let Err(error) = remove_target.and(remove_source) {
        return Err(format!("Cannot remove a temporary probe in the selected download folder: {error}. Choose another writable folder"));
    }
    linked.map_err(|e|format!("This download folder cannot create the hard links required for safe model downloads ({e}). Choose a folder on NTFS, APFS, ext4, or another filesystem with hard-link support; exFAT/FAT folders are unsupported. No model download was started"))
}

fn active(status: &str) -> bool {
    ["queued", "downloading", "verifying"].contains(&status)
}
fn reserved_bytes(jobs: &HashMap<String, DownloadJob>) -> u64 {
    jobs.values()
        .filter(|j| active(&j.status))
        .fold(0u64, |acc, j| {
            acc.saturating_add(j.total_bytes.saturating_sub(j.downloaded_bytes))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_paths_are_portable_without_rewriting_remote_file_names() {
        for invalid in [
            "CON.gguf",
            "nul.GGUF",
            "COM1/file.gguf",
            "aux.txt/model.gguf",
            "CON .gguf",
            "LPT¹.gguf",
            "model:weights.gguf",
            "dir./model.gguf",
            "dir /model.gguf",
            "foo//model.gguf",
            "weights?.gguf",
            "weights*.gguf",
            "models/\u{001b}.gguf",
        ] {
            assert!(validate_file(invalid).is_err(), "{invalid:?}");
        }
        for valid in [
            "Qwen3.8.Q4_K_M.gguf",
            "weights/模型.GGUF",
            "auxiliary/model-00001-of-00002.gguf",
            "COM10.gguf",
        ] {
            assert!(validate_file(valid).is_ok(), "{valid:?}");
        }
    }

    fn queue_fixture(root: &Path, state: &str) -> DownloadJob {
        DownloadJob {
            id: uuid::Uuid::new_v4().to_string(),
            repo: "owner/model".into(),
            file: "weights.gguf".into(),
            revision: "a".repeat(40),
            destination: root
                .join("owner--model/weights.gguf")
                .to_string_lossy()
                .into(),
            status: state.into(),
            downloaded_bytes: 1,
            total_bytes: 1024,
            bytes_per_second: 1_000_000.0,
            sha256: "b".repeat(64),
            error: None,
        }
    }

    #[test]
    fn interrupted_queue_restores_same_ids_and_actual_partials_without_starting_workers() {
        let root = std::env::temp_dir().join(format!("llama-deck-queue-{}", uuid::Uuid::new_v4()));
        let state = Downloads::load(&root.join("data")).unwrap();
        let job = queue_fixture(&root, "downloading");
        let partial = partial_path(Path::new(&job.destination), &job.sha256);
        std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
        std::fs::write(&partial, b"saved bytes").unwrap();
        state
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job.clone());
        state.persist().unwrap();
        drop(state);
        let restored = Downloads::load(&root.join("data")).unwrap();
        let jobs = restored.jobs.lock().unwrap();
        assert_eq!(jobs.len(), 1);
        let recovered = &jobs[&job.id];
        assert_eq!(recovered.status, "paused");
        assert_eq!(recovered.downloaded_bytes, 11);
        assert_eq!(recovered.bytes_per_second, 0.0);
        assert_eq!(recovered.revision, job.revision);
        assert_eq!(recovered.sha256, job.sha256);
        assert!(recovered.error.as_deref().unwrap().contains("app closed"));
        assert!(
            restored.cancellations.lock().unwrap().is_empty(),
            "Restoring history must not start a worker or access the network"
        );
        drop(jobs);
        assert_eq!(restored.active_count().unwrap(), 0);
        assert!(restored.restore_warning.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_history_requires_the_same_verified_file_and_missing_files_are_resumable() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-complete-{}", uuid::Uuid::new_v4()));
        let state = Downloads::load(&root.join("data")).unwrap();
        let job = queue_fixture(&root, "verifying");
        let destination = Path::new(&job.destination);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::write(destination, vec![0u8; job.total_bytes as usize]).unwrap();
        state
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job.clone());
        update(&state, &job.id, |job| {
            job.status = "completed".into();
            job.downloaded_bytes = job.total_bytes;
        })
        .unwrap();
        let restored = Downloads::load(&root.join("data")).unwrap();
        assert_eq!(restored.jobs.lock().unwrap()[&job.id].status, "completed");
        std::fs::remove_file(destination).unwrap();
        let restored = Downloads::load(&root.join("data")).unwrap();
        assert_eq!(restored.jobs.lock().unwrap()[&job.id].status, "paused");
        assert_eq!(restored.jobs.lock().unwrap()[&job.id].downloaded_bytes, 0);
        std::fs::write(destination, b"another file").unwrap();
        let restored = Downloads::load(&root.join("data")).unwrap();
        assert_eq!(restored.jobs.lock().unwrap()[&job.id].status, "failed");
        assert_eq!(std::fs::read(destination).unwrap(), b"another file");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn crash_after_finalizing_can_verify_the_same_file_offline_without_overwriting_changes() {
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir().join(format!(
                "llama-deck-finalize-crash-{}",
                uuid::Uuid::new_v4()
            ));
            let state = Downloads::load(&root.join("data")).unwrap();
            let mut job = queue_fixture(&root, "verifying");
            let content = vec![b'a'; job.total_bytes as usize];
            job.sha256 = format!("{:x}", Sha256::digest(&content));
            let destination = PathBuf::from(&job.destination);
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::write(&destination, &content).unwrap();
            // Simulate promotion succeeding before a crash could checkpoint
            // the completed state/fingerprint; no full-model hash at app open.
            state
                .jobs
                .lock()
                .unwrap()
                .insert(job.id.clone(), job.clone());
            state.persist().unwrap();
            drop(state);
            let state = Arc::new(Downloads::load(&root.join("data")).unwrap());
            assert_eq!(state.jobs.lock().unwrap()[&job.id].status, "paused");
            assert_eq!(
                state.jobs.lock().unwrap()[&job.id].downloaded_bytes,
                job.total_bytes
            );
            let resumed = resume(state.clone(), Client::new(), job.id.clone(), vec![])
                .await
                .unwrap();
            assert_eq!(resumed.id, job.id);
            let deadline = Instant::now() + Duration::from_secs(3);
            while state.cancellations.lock().unwrap().contains_key(&job.id) {
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(state.jobs.lock().unwrap()[&job.id].status, "completed");
            assert_eq!(state.jobs.lock().unwrap().len(), 1);
            assert_eq!(std::fs::read(&destination).unwrap(), content);
            std::fs::write(&destination, vec![b'b'; job.total_bytes as usize]).unwrap();
            let changed = Arc::new(Downloads::load(&root.join("data")).unwrap());
            assert_eq!(changed.jobs.lock().unwrap()[&job.id].status, "paused");
            resume(changed.clone(), Client::new(), job.id.clone(), vec![])
                .await
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while changed.cancellations.lock().unwrap().contains_key(&job.id) {
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(changed.jobs.lock().unwrap()[&job.id].status, "failed");
            assert!(changed.jobs.lock().unwrap()[&job.id]
                .error
                .as_deref()
                .unwrap()
                .contains("SHA-256"));
            assert_eq!(
                std::fs::read(&destination).unwrap(),
                vec![b'b'; job.total_bytes as usize]
            );
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn invalid_journals_are_preserved_and_replaced_without_losing_partial_files() {
        for bytes in [
            b"invalid json".to_vec(),
            vec![b'x'; MAX_JOURNAL_BYTES as usize + 1],
        ] {
            let root = std::env::temp_dir()
                .join(format!("llama-deck-corrupt-queue-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("downloads.json"), &bytes).unwrap();
            std::fs::write(root.join("weights.gguf.part"), b"keep partial").unwrap();
            let restored = Downloads::load(&root).unwrap();
            assert!(restored
                .restore_warning
                .as_deref()
                .unwrap()
                .contains("preserved at"));
            assert!(restored.jobs.lock().unwrap().is_empty());
            assert_eq!(
                std::fs::read(root.join("weights.gguf.part")).unwrap(),
                b"keep partial"
            );
            assert_eq!(
                std::fs::read_dir(&root)
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|entry| entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("downloads-invalid-"))
                    .count(),
                1
            );
            let journal: Journal =
                serde_json::from_slice(&std::fs::read(root.join("downloads.json")).unwrap())
                    .unwrap();
            assert!(journal.jobs.is_empty());
            assert!(Downloads::load(&root).unwrap().restore_warning.is_none());
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn journal_restore_never_reads_a_symlink_or_blocks_on_a_fifo() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-special-queue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("keep.txt");
        std::fs::write(&target, b"keep this file").unwrap();
        let journal = root.join("downloads.json");
        std::os::unix::fs::symlink(&target, &journal).unwrap();
        assert!(Downloads::load(&root).unwrap().restore_warning.is_some());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep this file");
        std::fs::remove_file(&journal).unwrap();
        let path = std::ffi::CString::new(journal.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let started = Instant::now();
        assert!(Downloads::load(&root).unwrap().restore_warning.is_some());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "A FIFO must be quarantined without waiting for a writer"
        );
        assert!(std::fs::metadata(&journal).unwrap().is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_restore_blocks_downloads_and_closing_never_erases_saved_history() {
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir()
                .join(format!("llama-deck-pending-queue-{}", uuid::Uuid::new_v4()));
            let loaded = Downloads::load(&root).unwrap();
            let job = queue_fixture(&root, "paused");
            loaded
                .jobs
                .lock()
                .unwrap()
                .insert(job.id.clone(), job.clone());
            loaded.persist().unwrap();
            let saved = std::fs::read(root.join("downloads.json")).unwrap();
            let pending = Arc::new(Downloads::pending(&root));
            assert!(!pending.is_ready());
            assert!(pending.persist().is_err());
            assert!(
                resume(pending.clone(), Client::new(), job.id.clone(), vec![])
                    .await
                    .unwrap_err()
                    .contains("restored")
            );
            assert!(start(
                pending.clone(),
                Client::new(),
                root.clone(),
                job.repo.clone(),
                job.file.clone(),
                job.revision.clone(),
                vec![]
            )
            .await
            .unwrap_err()
            .contains("restored"));
            pending.prepare_close().await.unwrap();
            assert_eq!(std::fs::read(root.join("downloads.json")).unwrap(), saved);
            pending.cancel_close();
            pending.restore_into(loaded).unwrap();
            assert!(pending.is_ready());
            assert_eq!(pending.jobs.lock().unwrap()[&job.id].status, "paused");
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn pause_acknowledges_worker_checkpoint_and_quit_blocks_new_downloads() {
        tauri::async_runtime::block_on(async {
            let root =
                std::env::temp_dir().join(format!("llama-deck-pause-{}", uuid::Uuid::new_v4()));
            let state = Arc::new(Downloads::load(&root.join("data")).unwrap());
            let job = queue_fixture(&root, "downloading");
            state
                .jobs
                .lock()
                .unwrap()
                .insert(job.id.clone(), job.clone());
            let flag = Arc::new(AtomicBool::new(false));
            state
                .cancellations
                .lock()
                .unwrap()
                .insert(job.id.clone(), flag.clone());
            let worker = state.clone();
            let id = job.id.clone();
            tokio::spawn(async move {
                cancelled(&flag).await;
                update(&worker, &id, |job| {
                    job.status = "paused".into();
                    job.bytes_per_second = 0.0;
                })
                .unwrap();
                worker.cancellations.lock().unwrap().remove(&id);
            });
            state.pause(&job.id).await.unwrap();
            assert_eq!(state.jobs.lock().unwrap()[&job.id].status, "paused");
            assert!(state.cancellations.lock().unwrap().is_empty());
            let restored = Downloads::load(&root.join("data")).unwrap();
            assert_eq!(restored.jobs.lock().unwrap()[&job.id].status, "paused");
            state.prepare_close().await.unwrap();
            let error = start(
                state.clone(),
                Client::new(),
                root.clone(),
                job.repo.clone(),
                job.file.clone(),
                job.revision.clone(),
                vec![],
            )
            .await
            .unwrap_err();
            assert!(error.contains("app is closing"));
            state.cancel_close();
            assert!(!state.closing.load(Ordering::Acquire));
            assert_eq!(
                state.jobs.lock().unwrap()[&job.id].status,
                "paused",
                "Canceling close must not resume downloads implicitly"
            );
            assert!(!std::fs::read_dir(root.join("data"))
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "tmp")));
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn inspection_rejects_full_bodies_and_mismatched_or_unbounded_ranges() {
        let partial = reqwest::StatusCode::PARTIAL_CONTENT;
        assert_eq!(
            validate_inspection_range(
                partial,
                Some("bytes 0-1023/4096"),
                Some(1024),
                0,
                1023,
                4096
            )
            .unwrap(),
            1024
        );
        for (status, range, length, start, end, total) in [
            (
                reqwest::StatusCode::OK,
                Some("bytes 0-1023/4096"),
                Some(1024),
                0,
                1023,
                4096,
            ),
            (
                partial,
                Some("bytes 1-1024/4096"),
                Some(1024),
                0,
                1023,
                4096,
            ),
            (
                partial,
                Some("bytes 0-1023/8192"),
                Some(1024),
                0,
                1023,
                4096,
            ),
            (partial, None, Some(1024), 0, 1023, 4096),
            (
                partial,
                Some("bytes 0-1023/4096"),
                Some(4096),
                0,
                1023,
                4096,
            ),
            (
                partial,
                Some("bytes 0-1023/1024"),
                Some(1024),
                0,
                1023,
                1023,
            ),
            (partial, None, None, 2048, 1023, 4096),
            (
                partial,
                None,
                None,
                0,
                MAX_INSPECTION_BYTES,
                MAX_INSPECTION_BYTES * 2,
            ),
        ] {
            assert!(validate_inspection_range(status, range, length, start, end, total).is_err());
        }
    }

    #[test]
    fn inspection_appends_ranges_and_does_not_download_the_model() {
        tauri::async_runtime::block_on(async {
            let mut data = Vec::from(*b"GGUF");
            data.extend(3u32.to_le_bytes());
            data.extend(0u64.to_le_bytes());
            data.extend(3u64.to_le_bytes());
            let string = |data: &mut Vec<u8>, value: &[u8]| {
                data.extend((value.len() as u64).to_le_bytes());
                data.extend(value);
            };
            string(&mut data, b"general.architecture");
            data.extend(8u32.to_le_bytes());
            string(&mut data, b"llama");
            string(&mut data, b"ignored.large_metadata");
            data.extend(8u32.to_le_bytes());
            string(&mut data, &vec![b'x'; 1024 * 1024 + 64]);
            string(&mut data, b"llama.block_count");
            data.extend(4u32.to_le_bytes());
            data.extend(32u32.to_le_bytes());
            data.resize(2 * 1024 * 1024, 0);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let mut ranges = Vec::new();
                for _ in 0..2 {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(stream.read_u8().await.unwrap());
                        assert!(request.len() < 8192);
                    }
                    let text = String::from_utf8(request).unwrap();
                    let range = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("range: bytes=")
                                .map(str::to_owned)
                        })
                        .unwrap();
                    let (start, end) = range.split_once('-').unwrap();
                    let start = start.parse::<usize>().unwrap();
                    let end = end.parse::<usize>().unwrap();
                    ranges.push((start, end));
                    let header = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{}\r\nConnection: close\r\n\r\n", end - start + 1, 10 * 1024 * 1024);
                    stream.write_all(header.as_bytes()).await.unwrap();
                    stream.write_all(&data[start..=end]).await.unwrap();
                }
                ranges
            });
            let metadata = inspect_header(
                &Client::new(),
                format!("http://{address}/model.gguf").parse().unwrap(),
                10 * 1024 * 1024,
            )
            .await
            .unwrap();
            assert_eq!(metadata["architecture"], "llama");
            assert_eq!(metadata["blockCount"], 32);
            assert_eq!(
                server.await.unwrap(),
                vec![(0, 1024 * 1024 - 1), (1024 * 1024, 2 * 1024 * 1024 - 1)]
            );
        });
    }

    #[test]
    fn inspection_rejects_200_before_waiting_for_a_large_body() {
        tauri::async_runtime::block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 8192];
                let read = stream.read(&mut request).await.unwrap();
                assert!(read > 0);
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000000000\r\n\r\n")
                    .await
                    .unwrap();
                std::future::pending::<()>().await;
            });
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                inspect_header(
                    &Client::new(),
                    format!("http://{address}/model.gguf").parse().unwrap(),
                    100_000_000_000,
                ),
            )
            .await;
            server.abort();
            assert!(result
                .unwrap()
                .unwrap_err()
                .contains("rejected without reading"));
        });
    }

    #[test]
    #[ignore = "requires a live Hugging Face connection; reads only a bounded pinned GGUF header"]
    fn live_pinned_gguf_header_inspection() {
        tauri::async_runtime::block_on(async {
            let metadata = inspect_repository_file(
                &Client::new(),
                "QuantFactory/SmolLM2-135M-Instruct-GGUF",
                "SmolLM2-135M-Instruct.Q4_K_M.gguf",
                "476854d00ede130660aba430d15f9347ad2e7d0e",
            )
            .await
            .unwrap();
            assert_eq!(metadata["architecture"], "llama");
            assert_eq!(metadata["blockCount"], 30);
            assert_eq!(metadata["attentionHeadCountKv"], 3);
            assert!(metadata["tensorDataBytes"].is_null());
        });
    }

    #[test]
    fn catalog_pagination_keeps_query_and_filter_and_rejects_untrusted_targets() {
        let first = search_url("Qwen Coder", None).unwrap();
        let mut next = first.clone();
        next.query_pairs_mut()
            .append_pair("cursor", "opaque+page/2=");
        let link = format!("<{}>; rel=\"next\"", next);
        let parsed = next_search_page(Some(&link), "Qwen Coder")
            .unwrap()
            .unwrap();
        assert_eq!(search_url("Qwen Coder", Some(&parsed)).unwrap(), next);
        assert!(search_url("a different search", Some(&parsed)).is_err());
        assert_eq!(next_search_page(None, "Qwen Coder").unwrap(), None);
        assert_eq!(
            next_search_page(
                Some("<https://huggingface.co/>; rel=\"prev\""),
                "Qwen Coder"
            )
            .unwrap(),
            None
        );
        for bad in [
            parsed.replace("https://huggingface.co", "https://127.0.0.1"),
            parsed.replace("https://", "http://"),
            parsed.replace("huggingface.co", "huggingface.co.evil.test"),
            parsed.replace("huggingface.co", "user@huggingface.co"),
            parsed.replace("huggingface.co", "huggingface.co:444"),
            parsed.replace("/api/models?", "/api/datasets?"),
            parsed.replace("filter=gguf", "filter=anything"),
            format!("{parsed}&search=Qwen+Coder"),
            format!("{parsed}&unexpected=true"),
            format!("{parsed}#fragment"),
        ] {
            assert!(search_url("Qwen Coder", Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn catalog_pagination_preserves_non_ascii_queries() {
        let mut url = search_url("日本語 / coder", None).unwrap();
        url.query_pairs_mut().append_pair("cursor", "next");
        assert!(search_url("日本語 / coder", Some(url.as_str())).is_ok());
        let malformed = format!("{}; rel=\"next\"", url);
        assert!(next_search_page(Some(&malformed), "日本語 / coder").is_err());
    }

    #[test]
    #[ignore = "requires a live Hugging Face connection"]
    fn live_catalog_pagination_follows_hub_links() {
        tauri::async_runtime::block_on(async {
            let client = Client::new();
            let first = search(&client, "Qwen", None).await.unwrap();
            assert_eq!(first["models"].as_array().unwrap().len(), 24);
            let next = first["nextCursor"].as_str().unwrap();
            let second = search(&client, "Qwen", Some(next)).await.unwrap();
            assert_eq!(second["models"].as_array().unwrap().len(), 24);
            assert_ne!(first["models"][0]["id"], second["models"][0]["id"]);
            assert!(second["nextCursor"].as_str().is_some());
        });
    }
    #[test]
    fn rejects_traversal_and_untrusted_catalog_paths() {
        assert!(validate_repo("ggml-org/model-GGUF").is_ok());
        assert!(validate_repo("../secret").is_err());
        for bad in [
            "../x.gguf",
            "/x.gguf",
            "a/../../x.gguf",
            "a\\x.gguf",
            "model.exe",
        ] {
            assert!(validate_file(bad).is_err(), "{bad}");
        }
        assert!(validate_file("Q4_K_M/model-00001-of-00003.gguf").is_ok());
    }

    #[test]
    fn hard_link_probe_cleans_up_without_changing_existing_models() {
        let root = std::env::temp_dir().join(format!(
            "llama-deck-link-probe-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let model = root.join("existing.gguf");
        std::fs::write(&model, b"existing model bytes").unwrap();
        ensure_hard_link_support(&root).unwrap();
        assert_eq!(std::fs::read(&model).unwrap(), b"existing model bytes");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        assert!(ensure_hard_link_support(&root.join("missing")).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sidecar_unlocks_while_a_duplicated_descriptor_is_still_open() {
        let path = std::env::temp_dir().join(format!("llama-deck-lock-{}", uuid::Uuid::new_v4()));
        let owner = PartialFileLock::acquire(&path).unwrap();
        let duplicate = owner.0.try_clone().unwrap();
        assert!(PartialFileLock::acquire(&path).is_err());
        drop(owner);
        let replacement = PartialFileLock::acquire(&path)
            .expect("Explicit unlock must release even while a cloned descriptor remains open");
        drop(replacement);
        drop(duplicate);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_partials_are_preserved_without_poisoning_gui_retry() {
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir()
                .join(format!("llama-deck-quarantine-{}", uuid::Uuid::new_v4()));
            tokio::fs::create_dir_all(&root).await.unwrap();
            let destination = root.join("model.gguf");
            let expected = "0".repeat(64);
            let partial = destination.with_extension(format!("gguf.{}.part", &expected[..16]));
            let state = Downloads::default();
            let client = Client::new();
            let cancel = AtomicBool::new(false);
            tokio::fs::write(&partial, b"bad").await.unwrap();
            let lock_path = partial.with_extension("part.lock");
            let owner = std::fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(&lock_path)
                .unwrap();
            fs2::FileExt::try_lock_exclusive(&owner).unwrap();
            let contention = transfer(
                &state,
                "test",
                &client,
                &destination,
                "owner/repo",
                "model.gguf",
                "revision",
                3,
                &expected,
                &cancel,
            )
            .await
            .unwrap_err();
            assert!(contention.contains("locked by another app"));
            assert_eq!(tokio::fs::read(&partial).await.unwrap(), b"bad");
            fs2::FileExt::unlock(&owner).unwrap();
            drop(owner);
            let error = transfer(
                &state,
                "test",
                &client,
                &destination,
                "owner/repo",
                "model.gguf",
                "revision",
                3,
                &expected,
                &cancel,
            )
            .await
            .unwrap_err();
            assert!(error.contains("Retry will start a fresh"), "{error}");
            assert!(!partial.exists());
            assert!(!destination.exists());
            tokio::fs::write(&partial, b"oversized").await.unwrap();
            let error = transfer(
                &state,
                "test",
                &client,
                &destination,
                "owner/repo",
                "model.gguf",
                "revision",
                3,
                &expected,
                &cancel,
            )
            .await
            .unwrap_err();
            assert!(error.contains("oversized"), "{error}");
            assert!(!partial.exists());
            assert!(!destination.exists());
            let mut files = tokio::fs::read_dir(&root).await.unwrap();
            let mut quarantined = 0;
            while let Some(file) = files.next_entry().await.unwrap() {
                if file.path() == lock_path {
                    assert_eq!(file.metadata().await.unwrap().len(), 0);
                    continue;
                }
                assert!(file.file_name().to_string_lossy().ends_with(".corrupt"));
                quarantined += 1;
            }
            assert_eq!(quarantined, 2);
            tokio::fs::remove_dir_all(root).await.unwrap();
        });
    }

    #[test]
    #[ignore = "Downloads a pinned 1.2 MB public GGUF to verify the real catalog, resume, and SHA-256 path"]
    fn verified_network_download_resumes_and_never_overwrites() {
        tauri::async_runtime::block_on(async {
            let root =
                std::env::temp_dir().join(format!("llama-deck-download-{}", uuid::Uuid::new_v4()));
            let repo = "ggml-org/models";
            let file = "tinyllamas/stories260K.gguf";
            let revision = "499bc8821c6b12b4e53c5bffcb21ec206f212d81";
            let expected = "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d";
            let destination = root.join("ggml-org--models").join(file);
            tokio::fs::create_dir_all(destination.parent().unwrap())
                .await
                .unwrap();
            let client = Client::builder()
                .connect_timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap();
            let url = format!("https://huggingface.co/{repo}/resolve/{revision}/{file}");
            let response = client
                .get(url)
                .header(header::RANGE, "bytes=0-65535")
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let data = response.bytes().await.unwrap();
            assert!(data.len() >= 65536);
            let partial = destination.with_extension(format!("gguf.{}.part", &expected[..16]));
            tokio::fs::write(&partial, &data[..65536]).await.unwrap();
            let state = Arc::new(Downloads::load(&root.join("queue")).unwrap());
            let job = start(
                state.clone(),
                client.clone(),
                root.clone(),
                repo.into(),
                file.into(),
                revision.into(),
                Vec::new(),
            )
            .await
            .unwrap();
            assert_eq!(job.downloaded_bytes, 65536);
            state.pause(&job.id).await.unwrap();
            assert_eq!(state.jobs.lock().unwrap()[&job.id].status, "paused");
            assert_eq!(state.jobs.lock().unwrap().len(), 1);
            drop(state);
            let state = Arc::new(Downloads::load(&root.join("queue")).unwrap());
            assert_eq!(state.jobs.lock().unwrap()[&job.id].status, "paused");
            assert!(state.cancellations.lock().unwrap().is_empty());
            let resumed = resume(state.clone(), client.clone(), job.id.clone(), vec![])
                .await
                .unwrap();
            assert_eq!(
                resumed.id, job.id,
                "Resume must reuse the same card identity after reopening"
            );
            assert_eq!(state.jobs.lock().unwrap().len(), 1);
            let started = Instant::now();
            loop {
                let job = state.jobs.lock().unwrap().get(&job.id).unwrap().clone();
                if job.status == "completed" {
                    break;
                }
                assert_ne!(job.status, "failed", "{:?}", job.error);
                assert!(started.elapsed().as_secs() < 120, "Download timed out");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            assert_eq!(
                tokio::fs::metadata(&destination).await.unwrap().len(),
                1185376
            );
            assert!(!partial.exists());
            assert!(destination.with_extension("gguf.source.json").is_file());
            let error = start(
                state.clone(),
                client.clone(),
                root.clone(),
                repo.into(),
                file.into(),
                revision.into(),
                Vec::new(),
            )
            .await
            .unwrap_err();
            assert!(error.contains("already available locally"));
            let models = crate::library::scan(&crate::settings::Settings {
                model_directories: vec![root.to_string_lossy().into()],
                ..Default::default()
            })
            .models;
            let model = models
                .iter()
                .find(|m| Path::new(&m.path).file_name() == Path::new(file).file_name())
                .unwrap();
            assert!(crate::library::StagedDeletion::prepare(
                model,
                model.size_bytes,
                &model.modified_at
            )
            .unwrap()
            .finish()
            .is_empty());
            assert!(!destination.exists());
            assert!(!destination.with_extension("gguf.source.json").exists());
            let repeated = start(
                state.clone(),
                client,
                root.clone(),
                repo.into(),
                file.into(),
                revision.into(),
                models,
            )
            .await
            .unwrap();
            assert_eq!(
                repeated.id, job.id,
                "A deleted file can be downloaded again without duplicating the history card"
            );
            let started = Instant::now();
            loop {
                let job = state
                    .jobs
                    .lock()
                    .unwrap()
                    .get(&repeated.id)
                    .unwrap()
                    .clone();
                if job.status == "completed" {
                    break;
                }
                assert_ne!(job.status, "failed", "{:?}", job.error);
                assert!(started.elapsed().as_secs() < 120, "Redownload timed out");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            assert!(destination.exists());
            tokio::fs::remove_dir_all(root).await.unwrap();
        });
    }
}
