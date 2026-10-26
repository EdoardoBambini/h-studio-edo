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
    time::Instant,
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
    pub jobs: Mutex<HashMap<String, DownloadJob>>,
    pub cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
}
impl Default for Downloads {
    fn default() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            cancellations: Mutex::new(HashMap::new()),
        }
    }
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
fn update(downloads: &Downloads, id: &str, f: impl FnOnce(&mut DownloadJob)) {
    if let Ok(mut jobs) = downloads.jobs.lock() {
        if let Some(job) = jobs.get_mut(id) {
            f(job);
        }
    }
}
pub async fn start(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
) -> Result<DownloadJob, String> {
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
    let partial = destination.with_extension(format!("gguf.{}.part", &expected[..16]));
    let partial_bytes = tokio::fs::metadata(&partial)
        .await
        .map(|m| m.len())
        .unwrap_or(0)
        .min(total);
    let job = DownloadJob {
        id: uuid::Uuid::new_v4().to_string(),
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
        .cancellations
        .lock()
        .map_err(lock_err)?
        .insert(job.id.clone(), cancellation.clone());
    let id = job.id.clone();
    let state = downloads.clone();
    tauri::async_runtime::spawn(async move {
        let result = transfer(
            &state,
            &id,
            &client,
            &destination,
            &repo,
            &file,
            &revision,
            total,
            &expected,
            &cancellation,
        )
        .await;
        if let Err(e) = result {
            update(&state, &id, |j| {
                j.status = if cancellation.load(Ordering::Relaxed) {
                    "paused"
                } else {
                    "failed"
                }
                .into();
                j.error = Some(e);
                j.bytes_per_second = 0.0;
            });
        }
        if let Ok(mut c) = state.cancellations.lock() {
            c.remove(&id);
        }
    });
    Ok(job)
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
    // Include the full immutable content hash in the partial name: a new upstream
    // revision can never accidentally resume bytes from another model.
    let partial = destination.with_extension(format!("gguf.{}.part", &expected[..16]));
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
        let response = request
            .send()
            .await
            .map_err(|e| format!("Download failed; retry to resume: {e}"))?;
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
        });
        while let Some(chunk) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                output.sync_data().await.map_err(|e| e.to_string())?;
                return Err("Paused; retry the same file to resume".into());
            }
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
            });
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
    });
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
    update(downloads, id, |j| {
        j.status = "completed".into();
        j.downloaded_bytes = total;
        j.bytes_per_second = 0.0;
        j.error = None;
    });
    Ok(())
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
            let state = Arc::new(Downloads::default());
            let job = start(
                state.clone(),
                client.clone(),
                root.clone(),
                repo.into(),
                file.into(),
                revision.into(),
            )
            .await
            .unwrap();
            assert_eq!(job.downloaded_bytes, 65536);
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
                state,
                client,
                root.clone(),
                repo.into(),
                file.into(),
                revision.into(),
            )
            .await
            .unwrap_err();
            assert!(error.contains("already exists"));
            tokio::fs::remove_dir_all(root).await.unwrap();
        });
    }
}
