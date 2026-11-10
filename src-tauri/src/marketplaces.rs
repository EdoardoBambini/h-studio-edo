//! Explicit marketplace subscriptions and reviewed, portable package installation.
//! Catalog refresh never executes code or authenticates a third-party service.
use crate::agent::AgentManager;
use base64::Engine;
use futures_util::{stream, StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::watch;
use url::Url;

const MAX_STORE: usize = 16 * 1024 * 1024;
const MAX_MANIFEST: usize = 2 * 1024 * 1024;
const MAX_PACKAGE: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
const PRESENTATION_SCHEMA: u32 = 3;
static STORE_GATE: Mutex<()> = Mutex::new(());
static INSTALL_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
type RefreshGate = tokio::sync::Mutex<()>;
static REFRESH_GATES: Mutex<BTreeMap<(PathBuf, String), Weak<RefreshGate>>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceInput {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub location: String,
    pub enabled: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceSource {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub location: String,
    pub format: String,
    pub enabled: bool,
    pub builtin: bool,
    pub last_refreshed: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub entry_count: usize,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceEntry {
    pub id: String,
    pub source_id: String,
    pub kind: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub website: String,
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_repository: Option<String>,
    pub compatible: bool,
    pub setup_notes: String,
    pub revision: String,
    pub installed: bool,
    #[serde(default)]
    pub enabled: Option<bool>,
    pub installed_integration_ids: Vec<String>,
    pub installed_skill_ids: Vec<String>,
    pub review: Value,
}
#[derive(Clone, Serialize, Deserialize)]
struct CachedEntry {
    public: MarketplaceEntry,
    package: Value,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedSource {
    public: MarketplaceSource,
    #[serde(default)]
    presentation_schema: u32,
    #[serde(default)]
    last_checked: Option<String>,
    #[serde(default)]
    refresh_failures: u8,
    #[serde(default)]
    entries: Vec<CachedEntry>,
}
#[derive(Clone, Serialize, Deserialize)]
struct OwnedSkill {
    name: String,
    token: String,
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    source_id: String,
    entry_id: String,
    revision: String,
    #[serde(default)]
    integration_ids: Vec<String>,
    #[serde(default)]
    skill_names: Vec<String>,
    #[serde(default)]
    skill_owners: Vec<OwnedSkill>,
    #[serde(default)]
    entry: Option<MarketplaceEntry>,
    #[serde(default)]
    package_path: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Store {
    sources: Vec<SavedSource>,
    #[serde(default)]
    receipts: Vec<Receipt>,
}
fn kind(value: &str) -> bool {
    matches!(value, "models" | "plugins" | "skills")
}
fn bounded(value: &str, limit: usize) -> String {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}
fn digest(value: &impl Serialize) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(value).map_err(|_| "Cannot serialize marketplace metadata")?
        )
    ))
}
fn defaults() -> Vec<SavedSource> {
    [
        (
            "huggingface",
            "Hugging Face",
            "models",
            "https://huggingface.co",
            "huggingface",
        ),
        (
            "mcp-registry",
            "MCP Registry",
            "plugins",
            "https://registry.modelcontextprotocol.io",
            "mcp-registry",
        ),
        (
            "openai-plugins",
            "OpenAI public plugins",
            "plugins",
            "https://github.com/openai/plugins",
            "github-marketplace",
        ),
        (
            "openai-community",
            "OpenAI community plugins",
            "plugins",
            "https://github.com/openai/community-plugins",
            "github-marketplace",
        ),
        (
            "openai-skills",
            "OpenAI public skills",
            "skills",
            "https://github.com/openai/skills",
            "github-skills",
        ),
    ]
    .into_iter()
    .map(|(id, name, kind, location, format)| SavedSource {
        presentation_schema: 0,
        last_checked: None,
        refresh_failures: 0,
        public: MarketplaceSource {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            location: location.into(),
            format: format.into(),
            enabled: true,
            builtin: true,
            last_refreshed: None,
            status: "notRefreshed".into(),
            error: None,
            entry_count: 0,
        },
        entries: vec![],
    })
    .collect()
}
fn store_path(data_dir: &Path) -> Result<PathBuf, String> {
    let root = data_dir.join("marketplaces");
    crate::agent_providers::private_directory(&root)?;
    Ok(root.join("sources.json"))
}
fn read(data_dir: &Path) -> Result<Store, String> {
    let path = store_path(data_dir)?;
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Store {
                sources: defaults(),
                receipts: vec![],
            })
        }
        Err(_) => return Err("Cannot inspect marketplace storage".into()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_STORE as u64 {
        return Err("Invalid marketplace storage".into());
    }
    crate::agent_providers::protect_path(&path, false)?;
    serde_json::from_slice(&fs::read(path).map_err(|_| "Cannot read marketplaces")?)
        .map_err(|_| "Marketplace storage could not be read; it has been retained".into())
}
fn write(data_dir: &Path, store: &Store) -> Result<(), String> {
    let path = store_path(data_dir)?;
    let bytes = serde_json::to_vec(store).map_err(|_| "Cannot serialize marketplaces")?;
    if bytes.len() > MAX_STORE {
        return Err("Marketplace storage exceeds its size limit".into());
    }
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
            .map_err(|_| "Cannot write marketplaces")?;
        crate::agent_providers::protect_path(&temp, false)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Cannot save marketplaces")?;
        fs::rename(&temp, path).map_err(|_| "Cannot replace marketplaces".to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
pub fn list(data_dir: &Path) -> Result<Vec<MarketplaceSource>, String> {
    Ok(read(data_dir)?
        .sources
        .into_iter()
        .map(|s| s.public)
        .collect())
}
fn source_location(location: &str, kind: &str) -> Result<(String, String), String> {
    let location = location.trim();
    if location.is_empty() || location.len() > 2048 || location.contains(['\0', '\n', '\r']) {
        return Err("Enter a marketplace location".into());
    }
    if let Some(github) = Github::parse(location)? {
        return Ok((
            github.location(),
            if kind == "skills" {
                "github-skills"
            } else {
                "github-marketplace"
            }
            .into(),
        ));
    }
    if location.starts_with("https://") {
        public_url(location)?;
        return Ok((location.into(), "manifest".into()));
    }
    let path = if location.starts_with("file:") {
        Url::parse(location)
            .map_err(|_| "Invalid marketplace file URL")?
            .to_file_path()
            .map_err(|_| "Use a local marketplace file")?
    } else {
        PathBuf::from(location)
    };
    if !path.is_absolute() {
        return Err("Use a GitHub repository, HTTPS manifest URL, or absolute local path".into());
    }
    let path = path
        .canonicalize()
        .map_err(|_| "The marketplace path is unavailable")?;
    Ok((path.to_string_lossy().into(), "local".into()))
}
pub fn save(data_dir: &Path, input: MarketplaceInput) -> Result<MarketplaceSource, String> {
    if !kind(&input.kind) || input.name.trim().is_empty() || input.name.len() > 120 {
        return Err("Choose a marketplace name and content type".into());
    }
    let (location, format) = source_location(&input.location, &input.kind)?;
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    if let Some(id) = input.id {
        let saved = store
            .sources
            .iter_mut()
            .find(|s| s.public.id == id)
            .ok_or("Marketplace no longer exists")?;
        if saved.public.builtin
            && (saved.public.location != location || saved.public.kind != input.kind)
        {
            return Err("Built-in marketplace addresses cannot be changed".into());
        }
        if saved.public.location != location || saved.public.kind != input.kind {
            saved.entries.clear();
            saved.public.last_refreshed = None;
            saved.public.entry_count = 0;
            saved.public.status = "notRefreshed".into();
            saved.last_checked = None;
            saved.refresh_failures = 0;
        }
        if input.enabled && !saved.public.enabled {
            saved.last_checked = None;
            saved.refresh_failures = 0;
        }
        saved.public.name = input.name.trim().into();
        saved.public.kind = input.kind;
        saved.public.location = location;
        if !saved.public.builtin {
            saved.public.format = format;
        }
        saved.public.enabled = input.enabled;
        let result = saved.public.clone();
        write(data_dir, &store)?;
        Ok(result)
    } else {
        if store.sources.len() >= 32 {
            return Err("Remove a marketplace before adding another (32 source limit)".into());
        }
        if store
            .sources
            .iter()
            .any(|s| s.public.location == location && s.public.kind == input.kind)
        {
            return Err("This marketplace is already added".into());
        }
        let public = MarketplaceSource {
            id: uuid::Uuid::new_v4().to_string(),
            name: input.name.trim().into(),
            kind: input.kind,
            location,
            format,
            enabled: input.enabled,
            builtin: false,
            last_refreshed: None,
            status: "notRefreshed".into(),
            error: None,
            entry_count: 0,
        };
        store.sources.push(SavedSource {
            presentation_schema: 0,
            last_checked: None,
            refresh_failures: 0,
            public: public.clone(),
            entries: vec![],
        });
        write(data_dir, &store)?;
        Ok(public)
    }
}
pub fn remove(data_dir: &Path, id: &str) -> Result<(), String> {
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    let source = store
        .sources
        .iter()
        .find(|s| s.public.id == id)
        .ok_or("Marketplace no longer exists")?;
    if source.public.builtin {
        return Err("Disable a built-in marketplace instead of removing it".into());
    }
    store.sources.retain(|s| s.public.id != id);
    write(data_dir, &store)
}

/// Reorder only the requested kind, using current records under the same write
/// gate as edits/refresh commits. A stale UI cannot remove a newly added source
/// or write an old copy of another source's credentials/cache metadata.
pub fn reorder(
    data_dir: &Path,
    entry_kind: &str,
    ids: &[String],
) -> Result<Vec<MarketplaceSource>, String> {
    if !kind(entry_kind) || ids.len() > 32 {
        return Err("Choose a marketplace type and its current source order".into());
    }
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    let current = store
        .sources
        .iter()
        .filter(|source| source.public.kind == entry_kind)
        .map(|source| source.public.id.as_str())
        .collect::<HashSet<_>>();
    let requested = ids.iter().map(String::as_str).collect::<HashSet<_>>();
    if requested.len() != ids.len() || current != requested {
        return Err(
            "The marketplace list changed. Move the source again using the current list.".into(),
        );
    }
    let mut ordered = ids
        .iter()
        .map(|id| {
            store
                .sources
                .iter()
                .find(|source| &source.public.id == id)
                .cloned()
                .ok_or("Marketplace no longer exists")
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    for source in &mut store.sources {
        if source.public.kind == entry_kind {
            *source = ordered.next().ok_or("Incomplete marketplace order")?;
        }
    }
    write(data_dir, &store)?;
    Ok(store
        .sources
        .into_iter()
        .map(|source| source.public)
        .collect())
}

fn public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_unspecified()
                && !ip.is_broadcast()
                && !ip.is_documentation()
                && ip.octets()[0] != 0
                && ip.octets()[0] < 224
                && !(ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
                && !(ip.octets()[0] == 198 && (18..=19).contains(&ip.octets()[1]))
                && !(ip.octets()[0] == 192 && ip.octets()[1] == 0 && ip.octets()[2] == 0)
        }
        IpAddr::V6(ip) => {
            !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_unique_local()
                && !ip.is_unicast_link_local()
                && ip
                    .to_ipv4_mapped()
                    .is_none_or(|v4| public_address(IpAddr::V4(v4)))
                && ip.segments()[0] & 0xff00 != 0xff00
                && ip.segments()[0] & 0xffc0 != 0xfec0
                && !(ip.segments()[0] == 0x2001 && ip.segments()[1] == 0xdb8)
                && !(ip.segments()[0] == 0x64 && ip.segments()[1] == 0xff9b)
        }
    }
}
pub(crate) fn public_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "Enter a complete HTTPS URL")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
        || value.len() > 4096
    {
        return Err(
            "Marketplace downloads require an HTTPS URL without credentials or a fragment".into(),
        );
    }
    let host = url.host_str().unwrap_or_default();
    if host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| !public_address(ip))
    {
        return Err("Marketplace downloads must use a public HTTPS address".into());
    }
    if url.query_pairs().any(|(key, _)| {
        [
            "token",
            "api_key",
            "apikey",
            "key",
            "secret",
            "password",
            "authorization",
            "access_token",
        ]
        .contains(&key.to_ascii_lowercase().as_str())
    }) {
        return Err("Keep credentials out of marketplace URLs".into());
    }
    Ok(url)
}
pub(crate) async fn public_download_client(location: &str) -> Result<reqwest::Client, String> {
    let url = public_url(location)?;
    let host = url
        .host_str()
        .ok_or("Invalid download host")?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| "Marketplace DNS lookup timed out")?
    .map_err(|_| "The marketplace host could not be resolved")?
    .collect::<Vec<SocketAddr>>();
    if addresses.is_empty()
        || addresses
            .iter()
            .any(|address| !public_address(address.ip()))
    {
        return Err("Marketplace hosts must resolve to public internet addresses".into());
    }
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(60))
        .user_agent(concat!("hStudio/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Cannot initialize marketplace downloads".into())
}
async fn get_bytes(
    location: &str,
    limit: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let url = public_url(location)?;
    let client = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),client=public_download_client(location)=>client?};
    get_bytes_with_client(&client, url, limit, cancel).await
}
async fn get_bytes_with_client(
    client: &reqwest::Client,
    url: Url,
    limit: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let response = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),result=client.get(url.clone()).timeout(Duration::from_secs(45)).send()=>result.map_err(|_|"The marketplace could not be reached")?};
    if !response.status().is_success() {
        return Err(format!(
            "Marketplace request returned HTTP {}",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err("Marketplace response exceeds its size limit".into());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = vec![];
    loop {
        let chunk = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),chunk=stream.next()=>chunk};
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|_| "Marketplace download was interrupted")?;
        if bytes.len() + chunk.len() > limit {
            return Err("Marketplace response exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
fn relative(value: &str) -> Result<String, String> {
    let value = value.trim_start_matches("./");
    if value.is_empty() || value.len() > 2048 || value.contains(['\\', ':', '\0', '\r', '\n']) {
        return Err("Invalid package-relative path".into());
    }
    let path = Path::new(value);
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("Package paths must remain inside their source".into());
    }
    Ok(value.trim_end_matches('/').into())
}
fn local_file(root: &Path, value: &str) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|_| "The marketplace package root is unavailable")?;
    let path = root.join(relative(value)?);
    let resolved = path
        .canonicalize()
        .map_err(|_| "A marketplace file is unavailable")?;
    if !resolved.starts_with(&root) {
        return Err("Marketplace paths must remain inside their source".into());
    }
    let meta = fs::symlink_metadata(&path).map_err(|_| "Cannot inspect marketplace file")?;
    if meta.file_type().is_symlink() {
        return Err("Marketplace files cannot be symbolic links".into());
    }
    Ok(resolved)
}
fn read_small(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Cannot inspect marketplace file")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit as u64 {
        return Err("Marketplace file is invalid or too large".into());
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .map_err(|_| "Cannot read marketplace file")?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read marketplace file")?;
    if bytes.len() > limit {
        return Err("Marketplace file exceeds its size limit".into());
    }
    Ok(bytes)
}
#[derive(Clone)]
struct Github {
    repo: String,
    reference: String,
    path: String,
}
impl Github {
    fn parse(value: &str) -> Result<Option<Self>, String> {
        if value.starts_with("https://github.com/") {
            let url = Url::parse(value).map_err(|_| "Invalid GitHub source URL")?;
            if url.query().is_some()
                || url.fragment().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(
                    "Use a GitHub source without credentials, query parameters or a fragment"
                        .into(),
                );
            }
        }
        let trimmed = value.trim().trim_end_matches('/').trim_end_matches(".git");
        let raw = if let Some(raw) = trimmed.strip_prefix("https://github.com/") {
            raw
        } else if !trimmed.contains(":") && trimmed.split('/').count() == 2 {
            trimmed
        } else {
            return Ok(None);
        };
        let parts = raw.split('/').collect::<Vec<_>>();
        if parts.len() < 2
            || parts[..2].iter().any(|s| {
                s.is_empty()
                    || !s
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            })
        {
            return Err("Use a GitHub owner/repository URL".into());
        }
        let (reference, path) = if parts.len() > 3 && matches!(parts[2], "tree" | "blob") {
            (parts[3].to_owned(), parts[4..].join("/"))
        } else if parts.len() == 2 {
            ("main".into(), String::new())
        } else {
            return Err("Use a GitHub repository or tree URL".into());
        };
        if !path.is_empty() {
            relative(&path)?;
        }
        if reference.is_empty()
            || reference.len() > 160
            || !reference
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err("Use a GitHub branch, tag or commit without path separators".into());
        }
        Ok(Some(Self {
            repo: format!("{}/{}", parts[0], parts[1]),
            reference,
            path,
        }))
    }
    fn location(&self) -> String {
        if self.path.is_empty() && self.reference == "main" {
            format!("https://github.com/{}", self.repo)
        } else {
            format!(
                "https://github.com/{}/tree/{}/{}",
                self.repo, self.reference, self.path
            )
        }
    }
    fn raw(&self, commit: &str, path: &str) -> Result<String, String> {
        let mut url = Url::parse(&format!(
            "https://raw.githubusercontent.com/{}/{commit}/",
            self.repo
        ))
        .map_err(|_| "Invalid GitHub source")?;
        {
            let mut segments = url.path_segments_mut().map_err(|_| "Invalid GitHub path")?;
            segments.pop_if_empty();
            for part in relative(path)?.split('/') {
                segments.push(part);
            }
        }
        Ok(url.to_string())
    }
}
fn value_string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
fn new_entry(
    source: &MarketplaceSource,
    id: &str,
    name: &str,
    description: &str,
) -> MarketplaceEntry {
    MarketplaceEntry {
        id: id.into(),
        source_id: source.id.clone(),
        kind: source.kind.clone(),
        name: bounded(name, 160),
        description: bounded(description, 2000),
        version: String::new(),
        website: source.location.clone(),
        icon: None,
        image_repository: None,
        compatible: false,
        setup_notes: String::new(),
        revision: String::new(),
        installed: false,
        enabled: None,
        installed_integration_ids: vec![],
        installed_skill_ids: vec![],
        review: json!({}),
    }
}
fn finish(mut public: MarketplaceEntry, package: Value) -> Result<CachedEntry, String> {
    if package["containsSymlinks"] == true {
        public.compatible = false;
        public.setup_notes =
            "This package contains symbolic links, which hStudio does not import.".into();
    }
    public.revision = digest(&json!({"entry":public,"package":package}))?;
    Ok(CachedEntry { public, package })
}
fn skill_metadata(body: &[u8], fallback: &str) -> (String, String) {
    std::str::from_utf8(body)
        .ok()
        .and_then(|body| crate::skill_metadata::parse(body).ok())
        .map(|metadata| (metadata.name, metadata.description))
        .unwrap_or_else(|| (fallback.into(), String::new()))
}

#[test]
fn marketplace_skill_metadata_uses_the_same_yaml_rules_as_imports_and_discovery() {
    assert_eq!(
        skill_metadata(b"---\nname: audit\ndescription: >-\n  Review patches and\n  identify regressions\n---\nInstructions", "fallback"),
        ("audit".into(), "Review patches and identify regressions".into())
    );
    assert_eq!(skill_metadata(b"---\nname: broken\ndescription: [not, text]\n---\nInstructions", "fallback"), ("fallback".into(), String::new()));
}
fn raster(bytes: &[u8], path: &str) -> Option<String> {
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return None;
    };
    if bytes.len() > 48 * 1024
        || !(path.ends_with(".png")
            || path.ends_with(".jpg")
            || path.ends_with(".jpeg")
            || path.ends_with(".webp"))
    {
        return None;
    }
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[derive(Clone)]
struct GitSnapshot {
    github: Github,
    commit: String,
    files: Arc<Vec<String>>,
    executables: Arc<HashSet<String>>,
    links: Arc<Vec<String>>,
    raw_client: Arc<tokio::sync::OnceCell<reqwest::Client>>,
}
impl GitSnapshot {
    async fn load(github: Github, cancel: &mut watch::Receiver<bool>) -> Result<Self, String> {
        let commit_url = format!(
            "https://api.github.com/repos/{}/commits/{}",
            github.repo, github.reference
        );
        let commit: Value =
            serde_json::from_slice(&get_bytes(&commit_url, 1024 * 1024, cancel).await?)
                .map_err(|_| "GitHub returned invalid revision metadata")?;
        let commit = value_string(&commit, "sha").to_owned();
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("GitHub did not return an immutable source revision".into());
        }
        let tree: Value = serde_json::from_slice(
            &get_bytes(
                &format!(
                    "https://api.github.com/repos/{}/git/trees/{commit}?recursive=1",
                    github.repo
                ),
                8 * 1024 * 1024,
                cancel,
            )
            .await?,
        )
        .map_err(|_| "GitHub returned invalid file metadata")?;
        if tree["truncated"] == true {
            return Err(
                "The repository tree is too large; use a smaller marketplace repository".into(),
            );
        }
        let rows = tree["tree"]
            .as_array()
            .ok_or("GitHub returned no source files")?;
        if rows.len() > 20000 {
            return Err("The repository tree exceeds the marketplace limit".into());
        }
        let files = rows
            .iter()
            .filter(|row| row["type"] == "blob" && row["mode"] != "120000")
            .filter_map(|row| row["path"].as_str())
            .filter(|path| relative(path).is_ok())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        Ok(Self {
            raw_client: Arc::new(tokio::sync::OnceCell::new()),
            github,
            commit,
            files: Arc::new(files),
            executables: Arc::new(
                rows.iter()
                    .filter(|row| row["mode"] == "100755")
                    .filter_map(|row| row["path"].as_str().map(str::to_owned))
                    .collect(),
            ),
            links: Arc::new(
                rows.iter()
                    .filter(|row| row["mode"] == "120000")
                    .filter_map(|row| row["path"].as_str().map(str::to_owned))
                    .collect(),
            ),
        })
    }
    async fn file(
        &self,
        path: &str,
        limit: usize,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Vec<u8>, String> {
        if !self.files.iter().any(|p| p == path) {
            return Err("A marketplace package file is unavailable".into());
        }
        let location = self.github.raw(&self.commit, path)?;
        let url = public_url(&location)?;
        // All files in this immutable snapshot share one validated raw host.
        // OnceCell coalesces concurrent DNS lookups; the client pools TLS/HTTP.
        let client = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            client = self.raw_client.get_or_try_init(|| public_download_client(&location)) => client?,
        };
        get_bytes_with_client(client, url, limit, cancel).await
    }
    fn package(&self, path: &str) -> Value {
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let files=self.files.iter().filter_map(|file|{
            if let Some(relative)=file.strip_prefix(&prefix){Some(json!({"path":file,"relativePath":relative,"executable":self.executables.contains(file)}))}
            else if !file.contains('/')&&matches!(file.to_ascii_uppercase().as_str(),"LICENSE"|"LICENSE.TXT"|"LICENSE.MD"|"NOTICE"|"NOTICE.TXT"){Some(json!({"path":file,"relativePath":format!(".hstudio-source-notices/{file}"),"executable":false}))}
            else{None}
        }).collect::<Vec<_>>();
        json!({"type":"github","repo":self.github.repo,"commit":self.commit,"path":path,"files":files,"containsSymlinks":self.links.iter().any(|file|file.starts_with(&prefix))})
    }
}
#[derive(Clone)]
enum Files {
    Git(GitSnapshot),
    Local {
        root: PathBuf,
        files: Arc<Vec<String>>,
    },
}
impl Files {
    fn paths(&self) -> &[String] {
        match self {
            Self::Git(git) => &git.files,
            Self::Local { files, .. } => files,
        }
    }
    async fn read(
        &self,
        path: &str,
        limit: usize,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Vec<u8>, String> {
        match self {
            Self::Git(git) => git.file(path, limit, cancel).await,
            Self::Local { root, .. } => read_small(&local_file(root, path)?, limit),
        }
    }
    fn package(&self, path: &str) -> Value {
        match self {
            Self::Git(git) => git.package(path),
            Self::Local { root, .. } => json!({"type":"local","root":root,"path":path}),
        }
    }
}
fn local_index(root: &Path) -> Result<Files, String> {
    let root = root
        .canonicalize()
        .map_err(|_| "The marketplace root is unavailable")?;
    let mut files = vec![];
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .max_depth(16)
    {
        let entry = entry.map_err(|_| "Cannot inspect marketplace package files")?;
        if entry.file_type().is_symlink() {
            continue;
        }
        if entry.file_type().is_file() {
            let path = entry
                .path()
                .strip_prefix(&root)
                .map_err(|_| "Invalid marketplace file")?
                .to_string_lossy()
                .replace('\\', "/");
            relative(&path)?;
            files.push(path);
            if files.len() > 20000 {
                return Err("The local marketplace contains too many files".into());
            }
        }
    }
    Ok(Files::Local {
        root,
        files: Arc::new(files),
    })
}
fn skill_paths(files: &Files, root: &str) -> Vec<String> {
    let prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{}/", root.trim_end_matches('/'))
    };
    files
        .paths()
        .iter()
        .filter_map(|path| {
            let rest = path.strip_prefix(&prefix)?;
            if rest == "SKILL.md" {
                Some(root.into())
            } else {
                rest.strip_suffix("/SKILL.md")
                    .filter(|p| !p.contains('/'))
                    .map(|name| format!("{prefix}{name}"))
            }
        })
        .collect()
}
fn validate_mcp(value: &Value) -> Result<(), String> {
    let servers = value
        .as_object()
        .ok_or("Plugin MCP configuration must be an object")?;
    if servers.len() > 16 {
        return Err("A plugin may declare at most 16 MCP servers".into());
    }
    for (name, server) in servers {
        if name.is_empty() || name.len() > 120 || !server.is_object() {
            return Err("Invalid plugin MCP server".into());
        }
        // Only package-root substitution is portable. User environment and
        // command placeholders need a manually reviewed connection recipe.
        for text in ["command", "url", "cwd"].into_iter().filter_map(|key| server[key].as_str())
            .chain(server["args"].as_array().into_iter().flatten().filter_map(Value::as_str),
            )
            .chain(["env", "headers"].into_iter().flat_map(|key| {
                server[key].as_object().into_iter().flatten().filter_map(|(_, value)| value.as_str())
            }))
        {
            if unresolved_setting(text) {
                return Err("This plugin needs values that must be configured manually. Add its MCP connection using the reviewed settings.".into());
            }
        }
        if let Some(url) = server["url"].as_str() {
            crate::integrations::validate_endpoint(url)?;
            if server["type"]
                .as_str()
                .is_some_and(|kind| !matches!(kind, "http" | "streamable-http"))
            {
                return Err("This plugin requires an unsupported MCP transport".into());
            }
        } else {
            let command = server["command"]
                .as_str()
                .ok_or("The plugin has no portable MCP command or endpoint")?;
            if command.is_empty() || command.len() > 2048 || command.contains(['\0', '\n', '\r']) {
                return Err("Invalid plugin command".into());
            }
            if server.get("args").is_some_and(|v| {
                v.as_array().is_none_or(|args| {
                    args.len() > 64
                        || args.iter().any(|arg| {
                            arg.as_str()
                                .is_none_or(|a| a.len() > 4096 || a.contains('\0'))
                        })
                })
            }) {
                return Err("Invalid plugin command arguments".into());
            }
        }
        for key in ["env", "headers"] {
            if let Some(values) = server.get(key) {
                let values = values
                    .as_object()
                    .ok_or("Plugin environment and headers must be objects")?;
                if values.len() > 64 {
                    return Err("Plugin configuration has too many fields".into());
                }
                for (name, value) in values {
                    let text = value
                        .as_str()
                        .ok_or("Plugin configuration values must be text")?;
                    if text.len() > 4096 || name.len() > 128 || text.contains(['\0', '\r', '\n']) {
                        return Err("Invalid plugin configuration field".into());
                    }
                    let sensitive = name.to_ascii_lowercase();
                    if [
                        "token",
                        "secret",
                        "password",
                        "authorization",
                        "api_key",
                        "apikey",
                    ]
                    .iter()
                    .any(|word| sensitive.contains(word))
                        && !text.is_empty()
                        && !text.contains("${")
                    {
                        return Err("A public plugin cannot embed credentials; configure them after installation".into());
                    }
                }
            }
        }
    }
    Ok(())
}
fn unresolved_setting(value: &str) -> bool {
    value.replace("${CLAUDE_PLUGIN_ROOT}", "")
        .replace("${CODEX_PLUGIN_ROOT}", "")
        .replace("${PLUGIN_ROOT}", "").contains("${")
}
async fn plugin_entry(
    source: &MarketplaceSource,
    files: &Files,
    id: &str,
    path: &str,
    mut cancel: watch::Receiver<bool>,
) -> Result<CachedEntry, String> {
    let path = relative(path)?;
    let manifest_paths = [
        format!("{path}/plugin.json"),
        format!("{path}/.codex-plugin/plugin.json"),
        format!("{path}/.claude-plugin/plugin.json"),
    ];
    let manifest_path = manifest_paths
        .iter()
        .find(|p| files.paths().contains(p))
        .ok_or("This plugin has no supported manifest")?;
    let manifest: Value =
        serde_json::from_slice(&files.read(manifest_path, 128 * 1024, &mut cancel).await?)
            .map_err(|_| "Plugin manifest is invalid")?;
    let portable = manifest_path == &format!("{path}/plugin.json");
    let overlay = if portable {
        if manifest["extensions"]["com.openai"].is_object() {
            manifest["extensions"]["com.openai"].clone()
        } else {
            let location = format!("{path}/.codex-plugin/plugin.json");
            if files.paths().contains(&location) {
                serde_json::from_slice::<Value>(
                    &files.read(&location, 128 * 1024, &mut cancel).await?,
                )
                .map_err(|_| "Plugin presentation manifest is invalid")?
            } else {
                json!({})
            }
        }
    } else {
        manifest.clone()
    };
    let mut public = new_entry(
        source,
        id,
        overlay["interface"]["displayName"]
            .as_str()
            .or_else(|| manifest["name"].as_str())
            .unwrap_or(id),
        overlay["interface"]["shortDescription"]
            .as_str()
            .or_else(|| manifest["description"].as_str())
            .unwrap_or(""),
    );
    public.version = bounded(value_string(&manifest, "version"), 120);
    public.website = overlay["interface"]["websiteURL"]
        .as_str()
        .or_else(|| manifest["homepage"].as_str())
        .or_else(|| manifest["repository"].as_str())
        .filter(|url| public_url(url).is_ok())
        .unwrap_or(&source.location)
        .into();
    let skills_spec = if portable {
        json!("./skills")
    } else {
        manifest
            .get("skills")
            .cloned()
            .unwrap_or_else(|| json!("./skills"))
    };
    let skills_roots = if let Some(value) = skills_spec.as_str() {
        vec![value.to_string()]
    } else {
        skills_spec
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let mut skills = vec![];
    for root in skills_roots {
        let root = format!("{path}/{}", relative(&root)?);
        skills.extend(skill_paths(files, &root));
    }
    skills.sort();
    skills.dedup();
    if skills.len() > 32 {
        return Err("This plugin contains too many skills".into());
    }
    let mcp_spec = if portable {
        json!("./mcp.json")
    } else {
        manifest
            .get("mcpServers")
            .cloned()
            .unwrap_or_else(|| json!("./.mcp.json"))
    };
    let mut mcp = json!({});
    if let Some(location) = mcp_spec.as_str() {
        let location = format!("{path}/{}", relative(location)?);
        if files.paths().contains(&location) {
            let parsed: Value =
                serde_json::from_slice(&files.read(&location, 128 * 1024, &mut cancel).await?)
                    .map_err(|_| "Plugin MCP configuration is invalid")?;
            mcp = parsed.get("mcpServers").cloned().unwrap_or(parsed);
        }
    } else if mcp_spec.is_object() {
        mcp = mcp_spec;
    }
    let validation = validate_mcp(&mcp);
    let hosted_only = overlay.get("apps").is_some() && mcp.as_object().is_none_or(|m| m.is_empty());
    let hooks = overlay
        .get("hooks")
        .is_some_and(|hooks| hooks.as_object().is_none_or(|h| !h.is_empty()))
        || files.paths().contains(&format!("{path}/hooks.json"));
    public.compatible = validation.is_ok()
        && !hosted_only
        && (!skills.is_empty() || mcp.as_object().is_some_and(|m| !m.is_empty()));
    public.setup_notes = if hosted_only {
        "This package depends on ChatGPT-hosted app connections. Its hosted tools cannot be installed into hStudio.".into()
    } else if let Err(error) = validation {
        error
    } else if !public.compatible {
        "This package has no portable skills or supported MCP servers.".into()
    } else if hooks {
        "Installs portable skills and MCP configuration. Lifecycle hooks, commands and agents are not executed or registered.".into()
    } else {
        "Installs the listed skills and MCP configuration. Connect and authorize services separately before using their tools.".into()
    };
    if let Some(icon) = overlay["interface"]["logo"]
        .as_str()
        .filter(|path| path.ends_with(".png") || path.ends_with(".jpg") || path.ends_with(".webp"))
    {
        let icon_path = format!("{path}/{}", relative(icon)?);
        if let Ok(bytes) = files.read(&icon_path, 48 * 1024, &mut cancel).await {
            public.icon = raster(&bytes, icon);
        }
    }
    let mut readme = overlay["interface"]["longDescription"]
        .as_str()
        .unwrap_or(&public.description)
        .to_owned();
    for name in ["README.md", "readme.md", "Readme.md"] {
        let file = format!("{path}/{name}");
        if files.paths().contains(&file) {
            if let Ok(bytes) = files.read(&file, 64 * 1024, &mut cancel).await {
                if let Ok(body) = String::from_utf8(bytes) {
                    readme = body;
                    break;
                }
            }
        }
    }
    let bundled_connections=mcp.as_object().into_iter().flatten().map(|(name,server)|json!({"name":name,"transport":if server["url"].is_string(){"http"}else{"stdio"},"url":server["url"].as_str().map(|v|bounded(v,2048)),"command":server["command"].as_str().map(|v|bounded(v,256))})).collect::<Vec<_>>();
    let mut bundled_skills = vec![];
    for skill_path in &skills {
        let body = files
            .read(&format!("{skill_path}/SKILL.md"), 64 * 1024, &mut cancel)
            .await?;
        let fallback = skill_path.rsplit('/').next().unwrap_or("skill");
        let (name, description) = skill_metadata(&body, fallback);
        let interface_path = format!("{skill_path}/agents/openai.yaml");
        let interface = if files.paths().contains(&interface_path) {
            crate::integration_skills::parse_interface(
                &files.read(&interface_path, 32 * 1024, &mut cancel).await?,
            )
        } else {
            json!({})
        };
        bundled_skills.push(json!({"name":name,"displayName":interface["displayName"].as_str().unwrap_or(&name),"description":interface["shortDescription"].as_str().unwrap_or(&description),"path":skill_path}));
    }
    let mut registered_apps = vec![];
    let apps_spec = overlay.get("apps").cloned().unwrap_or(Value::Null);
    let apps = if let Some(location) = apps_spec.as_str() {
        let location = format!("{path}/{}", relative(location)?);
        if files.paths().contains(&location) {
            serde_json::from_slice::<Value>(&files.read(&location, 128 * 1024, &mut cancel).await?)
                .map_err(|_| "Plugin app mapping is invalid")?
        } else {
            json!({})
        }
    } else {
        apps_spec
    };
    if let Some(apps) = apps.get("apps").unwrap_or(&apps).as_object() {
        for (id, config) in apps.iter().take(64) {
            registered_apps.push(json!({"id":bounded(id,160),"name":config["name"].as_str().or_else(||config["displayName"].as_str()).map(|v|bounded(v,160)),"available":false,"reason":"This mapping refers to a registered ChatGPT app. It does not contain a portable MCP endpoint.","documentationUrl":"https://developers.openai.com/plugins/build/plugins"}));
        }
    }
    let mut metadata = json!({});
    for field in ["developerName", "category"] {
        if let Some(value) = overlay["interface"][field].as_str() {
            metadata[field] = json!(bounded(value, 160));
        }
    }
    if let Some(values) = overlay["interface"]["capabilities"].as_array() {
        metadata["capabilities"] = json!(values
            .iter()
            .take(16)
            .filter_map(Value::as_str)
            .map(|v| bounded(v, 100))
            .collect::<Vec<_>>());
    }
    for field in ["websiteURL", "privacyPolicyURL", "termsOfServiceURL"] {
        if let Some(value) = overlay["interface"][field]
            .as_str()
            .filter(|url| public_url(url).is_ok())
        {
            metadata[field] = json!(value);
        }
    }
    public.review = json!({"package":source.location,"path":path,"license":manifest["license"],"skills":skills,"mcpServers":mcp,"bundledConnections":bundled_connections,"bundledSkills":bundled_skills,"registeredApps":registered_apps,"metadata":metadata,"readme":readme,"content":readme,"ignoredSurfaces":if hooks{json!(["hooks","agents","commands"])}else{json!([])}});
    let mut package = files.package(&path);
    package["standard"] = json!(true);
    if let Files::Local { root, .. } = files {
        package["contentSha256"] = json!(package_tree_hash(&local_file(root, &path)?)?);
    }
    package["skills"] = json!(skills);
    package["mcpServers"] = mcp;
    finish(public, package)
}
async fn skill_entry(
    source: &MarketplaceSource,
    files: &Files,
    path: &str,
    id: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<CachedEntry, String> {
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    let body = files
        .read(&format!("{prefix}SKILL.md"), 64 * 1024, cancel)
        .await?;
    let body = String::from_utf8(body).map_err(|_| "SKILL.md must contain UTF-8 text")?;
    let (name, agent_description) = skill_metadata(body.as_bytes(), id);
    let mut public = new_entry(source, id, &name, &agent_description);
    let interface_path = format!("{prefix}agents/openai.yaml");
    let interface = if files.paths().contains(&interface_path) {
        crate::integration_skills::parse_interface(
            &files.read(&interface_path, 32 * 1024, cancel).await?,
        )
    } else {
        json!({})
    };
    if let Some(display) = interface["displayName"].as_str() {
        public.name = bounded(display, 160);
    }
    if let Some(description) = interface["shortDescription"].as_str() {
        public.description = bounded(description, 2000);
    }
    for key in ["iconSmall", "iconLarge"] {
        if let Some(asset) = interface[key].as_str() {
            let Ok(asset) = relative(asset) else { continue };
            let file = format!("{prefix}{asset}");
            if !files.paths().contains(&file) {
                continue;
            }
            if let Ok(bytes) = files.read(&file, 256 * 1024, cancel).await {
                if let Ok(icon) = crate::integration_icons::from_bytes(&bytes) {
                    public.icon = Some(icon);
                    break;
                }
            }
        }
    }
    public.compatible = true;
    public.version = git_revision(files);
    public.review = json!({"package":source.location,"path":path,"name":name,"agentDescription":agent_description,"content":crate::integration_skills::markdown_body(&body),"license":"Preserves the package's LICENSE files. Review its upstream license before redistributing."});
    public.setup_notes="Installs this skill's instructions and supporting files; no scripts run during installation.".into();
    finish(public, files.package(path))
}
async fn from_github(
    source: &MarketplaceSource,
    cancel: &mut watch::Receiver<bool>,
    cached: Option<&SavedSource>,
) -> Result<Vec<CachedEntry>, String> {
    let github = Github::parse(&source.location)?.ok_or("Use a GitHub repository source")?;
    let git = GitSnapshot::load(github, cancel).await?;
    if let Some(cached) = cached.filter(|cached| reusable_git_catalog(cached, &git.commit)) {
        return Ok(cached.entries.clone());
    }
    let files = Files::Git(git.clone());
    if source.kind == "skills" && !git.github.path.ends_with(".json") {
        let root = if git.github.path.is_empty() {
            if !skill_paths(&files, "skills/.curated").is_empty() {
                "skills/.curated"
            } else if !skill_paths(&files, "skills").is_empty() {
                "skills"
            } else {
                ""
            }
        } else {
            &git.github.path
        };
        let paths = skill_paths(&files, root);
        if paths.len() > MAX_ENTRIES {
            return Err("This skills catalog exceeds 512 entries".into());
        }
        let results = stream::iter(paths.into_iter().map(|path| {
            let files = files.clone();
            let source = source.clone();
            let mut cancel = cancel.clone();
            async move {
                let fallback = path
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("skill");
                skill_entry(&source, &files, &path, fallback, &mut cancel).await
            }
        }))
        .buffer_unordered(8)
        .collect::<Vec<Result<CachedEntry, String>>>()
        .await;
        return results.into_iter().collect();
    }
    let manifest_path = if git.github.path.ends_with(".json") {
        git.github.path.clone()
    } else if git.github.path.is_empty() {
        if files
            .paths()
            .iter()
            .any(|p| p == ".agents/plugins/marketplace.json")
        {
            ".agents/plugins/marketplace.json".into()
        } else {
            ".claude-plugin/marketplace.json".into()
        }
    } else {
        format!("{}/.agents/plugins/marketplace.json", git.github.path)
    };
    let manifest: Value =
        serde_json::from_slice(&files.read(&manifest_path, MAX_MANIFEST, cancel).await?)
            .map_err(|_| "The marketplace manifest is invalid")?;
    if manifest["schemaVersion"] == 1 {
        return own_manifest(source, &manifest, None);
    }
    let root = manifest_path
        .strip_suffix(".agents/plugins/marketplace.json")
        .or_else(|| manifest_path.strip_suffix(".claude-plugin/marketplace.json"))
        .unwrap_or("")
        .trim_end_matches('/');
    standard_plugins(source, &files, &manifest, root, cancel).await
}
fn reusable_git_catalog(cached: &SavedSource, commit: &str) -> bool {
    cached.presentation_schema == PRESENTATION_SCHEMA
        && cached.public.last_refreshed.is_some()
        && !cached.entries.is_empty()
        && cached.entries.iter().all(|entry| {
            entry.package["type"] == "github" && entry.package["commit"].as_str() == Some(commit)
        })
}
fn git_revision(files: &Files) -> String {
    match files {
        Files::Git(git) => git.commit.clone(),
        Files::Local { .. } => "local".into(),
    }
}
async fn standard_plugins(
    source: &MarketplaceSource,
    files: &Files,
    manifest: &Value,
    root: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<CachedEntry>, String> {
    let plugins = manifest["plugins"]
        .as_array()
        .ok_or("Marketplace manifest has no plugins list")?;
    if plugins.len() > MAX_ENTRIES {
        return Err("This marketplace exceeds 512 plugins".into());
    }
    stream::iter(plugins.iter().cloned().map(|record| {
        let source = source.clone();
        let files = files.clone();
        let root = root.to_owned();
        let cancel = cancel.clone();
        async move {
            let id = record["name"].as_str().ok_or("A marketplace plugin has no name")?;
            if id.len() > 160 || id.is_empty() {
                return Err("Invalid marketplace plugin name".into());
            }
            let source_kind = record["source"]["source"].as_str().unwrap_or("local");
            let path = record["source"]["path"].as_str().or_else(|| record["source"].as_str());
            if source_kind != "local" || path.is_none() {
                let mut public = new_entry(&source, id, id, "External plugin source");
                public.setup_notes = "This marketplace entry requires a different package source. Add its HTTPS or GitHub marketplace separately.".into();
                return finish(public, json!({}));
            }
            let path = relative(path.unwrap_or_default())?;
            let path = if root.is_empty() { path } else { format!("{root}/{path}") };
            plugin_catalog_result(&source, id, plugin_entry(&source, &files, id, &path, cancel).await)
        }
    }))
    .buffer_unordered(8)
    .try_collect()
    .await
}

fn plugin_catalog_result(
    source: &MarketplaceSource,
    id: &str,
    result: Result<CachedEntry, String>,
) -> Result<CachedEntry, String> {
    match result {
        Ok(entry) => Ok(entry),
        // Transport failures describe this refresh, not plugin compatibility.
        // Abort before committing any partial catalog; keep the prior snapshot.
        Err(error) if matches!(error.as_str(),
            "Cancelled" | "Marketplace DNS lookup timed out" | "The marketplace host could not be resolved"
            | "Cannot initialize marketplace downloads" | "The marketplace could not be reached"
            | "Marketplace download was interrupted") || error.starts_with("Marketplace request returned HTTP ") =>
        {
            Err(error)
        }
        Err(error) => {
            let mut public = new_entry(source, id, id, "");
            public.setup_notes = bounded(&error, 400);
            finish(public, json!({}))
        }
    }
}

fn sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn image_repository_entry(
    public: &mut MarketplaceEntry,
    repository: &str,
) -> Result<Value, String> {
    crate::downloads::validate_repo(repository)?;
    public.image_repository = Some(repository.into());
    public.compatible = true;
    public.setup_notes =
        "Choose a model file to review and verify its required files before downloading.".into();
    public.review["kind"] = json!("image");
    Ok(json!({"type":"imageRepository","repository":repository}))
}

fn manifest_model(public: &mut MarketplaceEntry, model: &Value) -> Result<Value, String> {
    public.review = model.clone();
    if let Some(repository) = model.get("imageRepository") {
        let repository = repository
            .as_str()
            .ok_or("An image model entry needs a Hugging Face repository in owner/name format")?;
        if ["url", "sha256", "fileName", "sizeBytes"]
            .iter()
            .any(|field| model.get(*field).is_some())
        {
            return Err(
                "An image model repository cannot be combined with a direct file download".into(),
            );
        }
        return image_repository_entry(public, repository);
    }
    public_url(value_string(model, "url"))?;
    if !sha256(value_string(model, "sha256")) {
        return Err("Model downloads require an SHA-256 checksum".into());
    }
    let name = value_string(model, "fileName");
    crate::downloads::validate_file(name)?;
    if name.contains(['/', '\\']) {
        return Err("Use a single GGUF filename for marketplace model downloads".into());
    }
    public.compatible = model["sizeBytes"].as_u64().is_some_and(|size| size > 0);
    public.setup_notes = if public.compatible {
        "Downloads this GGUF file into the configured models folder and verifies its SHA-256 checksum."
    } else {
        "This model needs a published positive sizeBytes value before hStudio can reserve disk space and download it."
    }.into();
    if crate::library::is_split_gguf(name) {
        public.compatible = false;
        public.setup_notes = "Split GGUF downloads are not supported. Download every shard externally, then scan their complete folder.".into();
    }
    Ok(json!({"type":"model","model":model}))
}

fn own_manifest(
    source: &MarketplaceSource,
    manifest: &Value,
    local_root: Option<&Path>,
) -> Result<Vec<CachedEntry>, String> {
    if manifest["schemaVersion"] != 1 {
        return Err(
            "Use hStudio marketplace schemaVersion 1 or a standard plugins marketplace".into(),
        );
    }
    let records = manifest["entries"]
        .as_array()
        .ok_or("Marketplace manifest needs an entries array")?;
    if records.len() > MAX_ENTRIES {
        return Err("A marketplace may contain at most 512 entries".into());
    }
    let mut entries = vec![];
    let mut seen = HashSet::new();
    for record in records {
        let entry_kind = record["kind"].as_str().unwrap_or(&source.kind);
        if entry_kind != source.kind {
            continue;
        }
        let id = value_string(record, "id");
        let name = value_string(record, "name");
        if id.is_empty() || id.len() > 160 || name.trim().is_empty() || !seen.insert(id.to_owned())
        {
            return Err("Marketplace entries require distinct IDs and names".into());
        }
        let mut public = new_entry(source, id, name, value_string(record, "description"));
        public.version = bounded(value_string(record, "version"), 120);
        public.website = record["website"]
            .as_str()
            .filter(|url| public_url(url).is_ok())
            .unwrap_or(&source.location)
            .into();
        let mut package = record.get("package").cloned().unwrap_or_else(|| json!({}));
        if entry_kind == "models" {
            let model = record
                .get("model")
                .ok_or("Model entries need download metadata")?;
            package = manifest_model(&mut public, model)?;
        } else {
            if let Some(url) = package["url"].as_str() {
                public_url(url)?;
                if !sha256(value_string(&package, "sha256")) {
                    return Err("Package downloads require an SHA-256 checksum".into());
                }
                package["type"] = json!("archive");
                let subpath = value_string(&package, "path");
                if !subpath.is_empty() {
                    relative(subpath)?;
                }
            } else if let Some(path) = package["path"].as_str() {
                let root =
                    local_root.ok_or("Relative packages require a local marketplace file")?;
                let resolved = local_file(root, path)?;
                if !resolved.is_dir() {
                    return Err("Local package paths must name directories".into());
                }
                package = json!({"type":"local","root":root,"path":relative(path)?,"contentSha256":package_tree_hash(&resolved)?});
            }
            let mcp = record
                .get("mcpServers")
                .cloned()
                .unwrap_or_else(|| json!({}));
            validate_mcp(&mcp)?;
            let skills = record
                .get("skills")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|path| {
                    path.as_str()
                        .ok_or("Skill paths must be strings")
                        .and_then(|path| {
                            relative(path).map_err(|_| "Skill paths must stay in their package")
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            if skills.len() > 32 {
                return Err("A package may contain at most 32 skills".into());
            }
            if entry_kind == "skills" && package["type"].as_str().is_none() {
                return Err("Skills need an HTTPS package download or local directory".into());
            }
            if entry_kind == "plugins"
                && mcp.as_object().is_none_or(|m| m.is_empty())
                && skills.is_empty()
            {
                return Err("Plugins must declare portable skills or MCP servers".into());
            }
            if !skills.is_empty() && package["type"].as_str().is_none() {
                return Err("Plugin skills require package metadata".into());
            }
            package["skills"] = json!(skills);
            package["mcpServers"] = mcp.clone();
            public.compatible = true;
            public.review = json!({"package":package,"mcpServers":mcp,"skills":skills,"license":record["license"]});
            public.setup_notes="Installs only the reviewed skills and MCP configuration. No setup scripts or hooks run.".into();
        }
        if let Some(icon) = record["icon"].as_str() {
            if icon.len() <= 70 * 1024 && icon.starts_with("data:image/") {
                if let Some((prefix, encoded)) = icon.split_once(";base64,") {
                    if matches!(
                        prefix,
                        "data:image/png" | "data:image/jpeg" | "data:image/webp"
                    ) {
                        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded)
                        {
                            public.icon = raster(
                                &bytes,
                                if prefix.ends_with("png") {
                                    "icon.png"
                                } else if prefix.ends_with("jpeg") {
                                    "icon.jpg"
                                } else {
                                    "icon.webp"
                                },
                            );
                        }
                    }
                }
            }
        }
        entries.push(finish(public, package)?);
    }
    Ok(entries)
}
async fn source_entries(
    data_dir: &Path,
    source: &MarketplaceSource,
    cancel: &mut watch::Receiver<bool>,
    cached: Option<&SavedSource>,
) -> Result<Vec<CachedEntry>, String> {
    match source.format.as_str() {
        "github-marketplace" | "github-skills" => from_github(source, cancel, cached).await,
        "huggingface" | "mcp-registry" => {
            live_entries(data_dir, source, "", None, cancel).await?;
            Ok(vec![])
        }
        "manifest" => {
            let value: Value =
                serde_json::from_slice(&get_bytes(&source.location, MAX_MANIFEST, cancel).await?)
                    .map_err(|_| "The marketplace returned invalid JSON")?;
            own_manifest(source, &value, None)
        }
        "local" => {
            let path = PathBuf::from(&source.location);
            let path = if path.is_dir() {
                let standard = path.join(".agents/plugins/marketplace.json");
                if standard.is_file() {
                    standard
                } else if path.join(".claude-plugin/marketplace.json").is_file() {
                    path.join(".claude-plugin/marketplace.json")
                } else {
                    path.join("marketplace.json")
                }
            } else {
                path
            };
            let value: Value = serde_json::from_slice(&read_small(&path, MAX_MANIFEST)?)
                .map_err(|_| "The marketplace file contains invalid JSON")?;
            let parent = path.parent().ok_or("Invalid marketplace location")?;
            let standard = path.ends_with(".agents/plugins/marketplace.json");
            let root = if standard {
                parent
                    .parent()
                    .and_then(Path::parent)
                    .ok_or("Invalid marketplace root")?
            } else if path.ends_with(".claude-plugin/marketplace.json") {
                parent.parent().ok_or("Invalid marketplace root")?
            } else {
                parent
            };
            let root = root
                .canonicalize()
                .map_err(|_| "The marketplace root is unavailable")?;
            if value.get("plugins").is_some() {
                let files = local_index(&root)?;
                standard_plugins(source, &files, &value, "", cancel).await
            } else {
                own_manifest(source, &value, Some(&root))
            }
        }
        _ => Err("Unsupported marketplace format".into()),
    }
}
pub async fn refresh(
    data_dir: &Path,
    id: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<MarketplaceSource, String> {
    refresh_with_policy(data_dir, id, cancel, true).await
}

fn refresh_due(source: &SavedSource, now: chrono::DateTime<chrono::Utc>) -> bool {
    if !source.public.enabled {
        return false;
    }
    let checked = source
        .last_checked
        .as_deref()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
        .map(|date| date.with_timezone(&chrono::Utc));
    if source.public.status == "error" {
        return checked.is_none_or(|checked| {
            let elapsed = now.signed_duration_since(checked).num_seconds();
            let delay =
                (15_i64 * (1_i64 << source.refresh_failures.saturating_sub(1).min(5))).min(300);
            elapsed < 0 || elapsed >= delay
        });
    }
    if source.presentation_schema != PRESENTATION_SCHEMA || source.public.last_refreshed.is_none() {
        return true;
    }
    let refreshed = source
        .public
        .last_refreshed
        .as_deref()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
        .map(|date| date.with_timezone(&chrono::Utc));
    refreshed.is_none_or(|date| {
        let elapsed = now.signed_duration_since(date).num_seconds();
        !(0..15 * 60).contains(&elapsed)
    })
}

fn refresh_gate(data_dir: &Path, id: &str) -> Result<Arc<RefreshGate>, String> {
    let mut gates = REFRESH_GATES
        .lock()
        .map_err(|_| "Marketplace refresh state unavailable")?;
    gates.retain(|_, gate| gate.strong_count() > 0);
    let key = (data_dir.to_path_buf(), id.to_owned());
    if let Some(gate) = gates.get(&key).and_then(Weak::upgrade) {
        return Ok(gate);
    }
    let gate = Arc::new(RefreshGate::new(()));
    gates.insert(key, Arc::downgrade(&gate));
    Ok(gate)
}

pub async fn sync_sources(
    data_dir: &Path,
    entry_kind: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<MarketplaceSource>, String> {
    if !kind(entry_kind) {
        return Err("Choose a marketplace type".into());
    }
    let ids = read(data_dir)?
        .sources
        .into_iter()
        .filter(|source| {
            source.public.kind == entry_kind && refresh_due(source, chrono::Utc::now())
        })
        .map(|source| source.public.id)
        .collect::<Vec<_>>();
    let refresh_cancel = cancel.clone();
    let jobs = stream::iter(ids.into_iter().map(|id| {
        let mut cancel = refresh_cancel.clone();
        async move {
            let _ = refresh_with_policy(data_dir, &id, &mut cancel, false).await;
        }
    }))
    .buffer_unordered(3)
    .collect::<Vec<_>>();
    tokio::select! {
        _ = cancel.changed() => return Err("Cancelled".into()),
        _ = jobs => {},
    }
    list(data_dir)
}

async fn refresh_with_policy(
    data_dir: &Path,
    id: &str,
    cancel: &mut watch::Receiver<bool>,
    force: bool,
) -> Result<MarketplaceSource, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let gate = refresh_gate(data_dir, id)?;
    let _refresh = tokio::select! {
        _ = cancel.changed() => return Err("Cancelled".into()),
        guard = gate.lock() => guard,
    };
    let source = read(data_dir)?
        .sources
        .into_iter()
        .find(|s| s.public.id == id)
        .ok_or("Marketplace no longer exists")?;
    if !source.public.enabled {
        return Err("Enable this marketplace before refreshing it".into());
    }
    if !force && !refresh_due(&source, chrono::Utc::now()) {
        return Ok(source.public);
    }
    let result = tokio::time::timeout(
        Duration::from_secs(90),
        source_entries(data_dir, &source.public, cancel, Some(&source)),
    )
    .await
    .unwrap_or_else(|_| {
        Err("Marketplace refresh timed out. Try again when the connection is stable.".into())
    });
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    let saved = store
        .sources
        .iter_mut()
        .find(|s| s.public.id == id)
        .ok_or("Marketplace was removed during refresh")?;
    if saved.public.location != source.public.location
        || saved.public.kind != source.public.kind
        || !saved.public.enabled
    {
        return Err("Marketplace settings changed during refresh; try again".into());
    }
    saved.last_checked = Some(chrono::Utc::now().to_rfc3339());
    match result {
        Ok(entries) => {
            saved.refresh_failures = 0;
            if !matches!(saved.public.format.as_str(), "huggingface" | "mcp-registry") {
                saved.entries = entries;
            }
            saved.presentation_schema = PRESENTATION_SCHEMA;
            saved.public.entry_count = saved.entries.len();
            saved.public.last_refreshed = Some(chrono::Utc::now().to_rfc3339());
            saved.public.status = "ready".into();
            saved.public.error = None;
            let public = saved.public.clone();
            write(data_dir, &store)?;
            Ok(public)
        }
        Err(error) => {
            saved.refresh_failures = saved.refresh_failures.saturating_add(1);
            saved.public.status = "error".into();
            saved.public.error = Some(bounded(&error, 400));
            write(data_dir, &store)?;
            Err(error)
        }
    }
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn skill_owner_path(data_dir: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_skill_name(name) {
        return Err("Invalid installed skill identity".into());
    }
    let root = data_dir
        .join("agent/skills")
        .canonicalize()
        .map_err(|_| "Installed skills are unavailable")?;
    let path = root.join(name);
    let meta = fs::symlink_metadata(&path).map_err(|_| "Installed skill is unavailable")?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("Installed skill is not a regular package directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("Installed skill cannot be a reparse point".into());
        }
    }
    if path
        .canonicalize()
        .map_err(|_| "Installed skill is unavailable")?
        .parent()
        != Some(root.as_path())
    {
        return Err("Installed skill is outside private storage".into());
    }
    Ok(path)
}
fn mark_skill_owner(
    data_dir: &Path,
    name: &str,
    source: &str,
    entry: &str,
) -> Result<OwnedSkill, String> {
    let owner = OwnedSkill {
        name: name.into(),
        token: uuid::Uuid::new_v4().to_string(),
    };
    let path = skill_owner_path(data_dir, name)?.join(".hstudio-origin.json");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| "Cannot record the installed skill's ownership")?;
    crate::agent_providers::protect_path(&path, false)?;
    file.write_all(
        json!({"sourceId":source,"entryId":entry,"token":owner.token})
            .to_string()
            .as_bytes(),
    )
    .and_then(|_| file.sync_all())
    .map_err(|_| "Cannot save installed skill ownership")?;
    Ok(owner)
}
fn owns_skill(data_dir: &Path, receipt: &Receipt, owner: &OwnedSkill) -> bool {
    let Ok(path) = skill_owner_path(data_dir, &owner.name) else {
        return false;
    };
    read_small(&path.join(".hstudio-origin.json"), 1024)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|value| {
            value["sourceId"] == receipt.source_id
                && value["entryId"] == receipt.entry_id
                && value["token"] == owner.token
        })
}
fn owned_skill_ids(data_dir: &Path, receipt: &Receipt) -> Vec<String> {
    receipt
        .skill_owners
        .iter()
        .filter(|owner| owns_skill(data_dir, receipt, owner))
        .filter_map(|owner| skill_id(data_dir, &owner.name))
        .collect()
}
fn receipt_entry(store: &Store, receipt: &Receipt) -> Option<MarketplaceEntry> {
    receipt.entry.clone().or_else(|| {
        store
            .sources
            .iter()
            .find(|source| source.public.id == receipt.source_id)
            .and_then(|source| {
                source
                    .entries
                    .iter()
                    .find(|entry| entry.public.id == receipt.entry_id)
            })
            .map(|entry| entry.public.clone())
    })
}
/// Installed package identity is independent of subscription visibility and never
/// requires a marketplace refresh or sends Markdown bodies to the sidebar.
pub fn installed_entries(manager: &AgentManager) -> Result<Vec<MarketplaceEntry>, String> {
    let store = read(manager.data_dir())?;
    Ok(store
        .receipts
        .iter()
        .filter_map(|receipt| {
            let mut entry = receipt_entry(&store, receipt)?;
            installed(manager.data_dir(), &mut entry, &store.receipts);
            entry.installed.then(|| listing_entry(entry))
        })
        .collect())
}
fn owned_package_path(data: &Path, receipt: &Receipt) -> Result<Option<PathBuf>, String> {
    let Some(path) = &receipt.package_path else {
        return Ok(None);
    };
    let root = data
        .join("marketplaces/packages")
        .canonicalize()
        .map_err(|_| "The private package cache is unavailable")?;
    let expected = root.join(format!(
        "{}-{}",
        digest(&json!([receipt.source_id, receipt.entry_id]))?,
        receipt
            .revision
            .get(..16)
            .ok_or("Invalid installed package revision")?
    ));
    if Path::new(path) != expected {
        return Err("The package cache no longer belongs to this installation".into());
    }
    let meta = match fs::symlink_metadata(&expected) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Cannot inspect the installed package cache".into()),
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("Installed package cache is not a regular directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("Installed package cache cannot be a reparse point".into());
        }
    }
    let marker: Value =
        serde_json::from_slice(&read_small(&expected.join(".hstudio-package.json"), 2048)?)
            .map_err(|_| "Invalid installed package inventory")?;
    if marker["revision"] != receipt.revision {
        return Err("The package cache no longer belongs to this installation".into());
    }
    Ok(Some(expected))
}
/// Remove only nodes that this receipt created. Reused/replaced skills remain
/// independently manageable rather than being deleted by a stale package name.
pub async fn uninstall(
    manager: Arc<AgentManager>,
    source_id: &str,
    entry_id: &str,
) -> Result<Value, String> {
    let install = INSTALL_GATE.lock().await;
    let source_id = source_id.to_owned();
    let entry_id = entry_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let _install=install;
        let _operation=manager.begin_local_operation()?;
        let data=manager.data_dir();
        let store=read(data)?;
        let receipt=store.receipts.iter().find(|receipt| receipt.source_id==source_id && receipt.entry_id==entry_id).cloned().ok_or("This package is not installed")?;
        crate::integration_skills::disabled_ids(data)?;
        let package=owned_package_path(data,&receipt)?.filter(|path|!store.receipts.iter().any(|other|(other.source_id!=source_id||other.entry_id!=entry_id)&&other.package_path.as_deref()==Some(path.to_string_lossy().as_ref())));
        let mut removed_integrations=vec![]; let mut removed_skills=vec![]; let mut preserved_skills=vec![];
        for id in &receipt.integration_ids { if manager.integrations.get(id).is_ok() { manager.integrations.delete(id)?; removed_integrations.push(id.clone()); } }
        for name in &receipt.skill_names {
            let Some(id)=skill_id(data,name) else {continue;};
            if receipt.skill_owners.iter().any(|owner|owner.name==*name && owns_skill(data,&receipt,owner)) {
                crate::integration_skills::delete(&manager,&id)?;
                removed_skills.push(id);
            } else { preserved_skills.push(id); }
        }
        if let Some(package)=package {fs::remove_dir_all(package).map_err(|_|"Cannot remove the installed package cache")?;}
        let _gate=STORE_GATE.lock().map_err(|_|"Marketplace storage unavailable")?;
        let mut current=read(data)?;
        current.receipts.retain(|r|r.source_id!=source_id || r.entry_id!=entry_id);
        write(data,&current)?;
        Ok(json!({"removedIntegrationIds":removed_integrations,"removedSkillIds":removed_skills,"preservedSkillIds":preserved_skills}))
    }).await.map_err(|_|"Package removal did not complete".to_owned())?
}

fn installed(data_dir: &Path, entry: &mut MarketplaceEntry, receipts: &[Receipt]) {
    let Some(receipt) = receipts
        .iter()
        .rev()
        .find(|r| r.source_id == entry.source_id && r.entry_id == entry.id)
    else {
        return;
    };
    let connections = read_small(
        &data_dir.join("integrations/connections.json"),
        2 * 1024 * 1024,
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .unwrap_or_else(|| json!([]));
    entry.installed_integration_ids = receipt
        .integration_ids
        .iter()
        .filter(|id| {
            connections.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["id"].as_str() == Some(id.as_str()))
            })
        })
        .cloned()
        .collect();
    entry.installed_skill_ids = owned_skill_ids(data_dir, receipt);
    entry.installed =
        !entry.installed_integration_ids.is_empty() || !entry.installed_skill_ids.is_empty();
    entry.enabled = entry.installed.then(|| {
        let disabled = crate::integration_skills::disabled_ids(data_dir);
        entry.installed_integration_ids.iter().all(|id| {
            connections.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["id"].as_str() == Some(id.as_str()) && row["enabled"] == true)
            })
        }) && disabled.is_ok_and(|disabled| {
            entry
                .installed_skill_ids
                .iter()
                .all(|id| !disabled.contains(id))
        })
    });
}
fn skill_id(data_dir: &Path, name: &str) -> Option<String> {
    let path = data_dir
        .join("agent/skills")
        .join(name)
        .join("SKILL.md")
        .canonicalize()
        .ok()?;
    let root = data_dir.join("agent/skills").canonicalize().ok()?;
    if !path.starts_with(root) || !path.is_file() {
        return None;
    }
    let hash = format!("{:x}", Sha256::digest(path.to_string_lossy().as_bytes()));
    Some(format!("local:{}:{name}", &hash[..12]))
}
fn listing_entry(mut entry: MarketplaceEntry) -> MarketplaceEntry {
    if let Some(review) = entry.review.as_object_mut() {
        let already_has_content = review
            .get("hasContent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_content = review
            .remove("content")
            .and_then(|v| v.as_str().map(|s| !s.is_empty()))
            .unwrap_or(false);
        let has_readme = review
            .remove("readme")
            .and_then(|v| v.as_str().map(|s| !s.is_empty()))
            .unwrap_or(false);
        review.insert(
            "hasContent".into(),
            json!(has_content || has_readme || already_has_content),
        );
    }
    entry
}
pub fn detail(
    manager: &AgentManager,
    source_id: &str,
    entry_id: &str,
) -> Result<MarketplaceEntry, String> {
    let store = read(manager.data_dir())?;
    let mut entry = store
        .sources
        .iter()
        .find(|s| s.public.id == source_id)
        .and_then(|source| source.entries.iter().find(|e| e.public.id == entry_id))
        .map(|cached| cached.public.clone())
        .or_else(|| {
            store
                .receipts
                .iter()
                .find(|r| r.source_id == source_id && r.entry_id == entry_id)
                .and_then(|receipt| receipt_entry(&store, receipt))
        })
        .ok_or("This package is no longer available")?;
    installed(manager.data_dir(), &mut entry, &store.receipts);
    if entry.kind == "plugins" && !entry.review["bundledConnections"].is_array() {
        let connections = if let Some(servers) = entry.review["mcpServers"].as_object() {
            servers.iter().map(|(name,server)|json!({"name":name,"transport":if server["url"].is_string(){"http"}else{"stdio"},"url":server["url"].as_str(),"command":server["command"].as_str()})).collect::<Vec<_>>()
        } else if entry.review["transport"].is_string() {
            vec![
                json!({"name":entry.name,"transport":entry.review["transport"],"url":entry.review["url"],"command":entry.review["command"]}),
            ]
        } else {
            vec![]
        };
        entry.review["bundledConnections"] = json!(connections);
    }
    if entry.kind == "plugins" && !entry.review["bundledSkills"].is_array() {
        entry.review["bundledSkills"] = json!(entry.review["skills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|path| json!({"name":path,"path":path}))
            .collect::<Vec<_>>());
        if let Some(receipt) = store
            .receipts
            .iter()
            .find(|r| r.source_id == source_id && r.entry_id == entry_id)
        {
            let all = manager.all_skills_for_session(&crate::agent::AgentSession::draft());
            entry.review["bundledSkills"] =
                json!(receipt
                    .skill_names
                    .iter()
                    .filter_map(|name| all.iter().find(|skill| skill.name == *name
                        && entry.installed_skill_ids.contains(&skill.id)))
                    .map(|skill| {
                        let mut metadata = crate::integration_skills::skill_presentation(skill);
                        metadata["name"] = json!(skill.name);
                        metadata["installedId"] = json!(skill.id);
                        metadata
                    })
                    .collect::<Vec<_>>());
        }
    }
    if let Some(skills) = entry.review["bundledSkills"].as_array_mut() {
        let all = manager.all_skills_for_session(&crate::agent::AgentSession::draft());
        for skill in skills {
            if let Some(found) = all.iter().find(|found| {
                entry.installed_skill_ids.contains(&found.id)
                    && skill["name"].as_str() == Some(found.name.as_str())
            }) {
                skill["installedId"] = json!(found.id);
            }
        }
    }
    entry.review["connections"]=json!(entry.installed_integration_ids.iter().filter_map(|id|manager.integrations.get(id).ok()).map(|connection|json!({"id":connection.id,"name":connection.name,"status":connection.status,"enabled":connection.enabled,"tools":connection.tools.iter().map(|tool|json!({"name":tool.name,"description":bounded(&tool.description,300)})).collect::<Vec<_>>()})).collect::<Vec<_>>());
    if entry.kind == "plugins" && entry.review["content"].as_str().is_none() {
        let mut readme = None;
        if let Some(receipt) = store
            .receipts
            .iter()
            .find(|receipt| receipt.source_id == source_id && receipt.entry_id == entry_id)
        {
            if let Some(package) = owned_package_path(manager.data_dir(), receipt)
                .ok()
                .flatten()
            {
                for name in ["README.md", "readme.md", "Readme.md"] {
                    if let Ok(bytes) = read_small(&package.join(name), 64 * 1024) {
                        if let Ok(body) = String::from_utf8(bytes) {
                            readme = Some(body);
                            break;
                        }
                    }
                }
            }
        }
        entry.review["content"] = json!(readme.unwrap_or_else(|| entry.description.clone()));
    }
    if entry.kind == "skills" {
        if let Some(id) = entry.installed_skill_ids.first() {
            if let Ok(detail) = crate::integration_skills::detail(manager, id) {
                entry.review["content"] = detail["content"].clone();
            }
        }
    }
    Ok(entry)
}
pub fn set_enabled(
    manager: &AgentManager,
    source_id: &str,
    entry_id: &str,
    enabled: bool,
) -> Result<(), String> {
    let store = read(manager.data_dir())?;
    let receipt = store
        .receipts
        .iter()
        .rev()
        .find(|r| r.source_id == source_id && r.entry_id == entry_id)
        .ok_or("This item is not installed")?;
    let skills = owned_skill_ids(manager.data_dir(), receipt);
    let connections = receipt
        .integration_ids
        .iter()
        .filter_map(|id| manager.integrations.get(id).ok())
        .collect::<Vec<_>>();
    if skills.is_empty() && connections.is_empty() {
        return Err("This item is no longer installed".into());
    }
    crate::integration_skills::disabled_ids(manager.data_dir())?;
    let mut changed: Vec<(String, bool)> = vec![];
    for connection in &connections {
        if let Err(error) = manager.integrations.set_enabled(&connection.id, enabled) {
            for (id, previous) in &changed {
                let _ = manager.integrations.set_enabled(id, *previous);
            }
            return Err(error);
        }
        changed.push((connection.id.clone(), connection.enabled));
    }
    if let Err(error) =
        crate::integration_skills::set_ids_enabled(manager.data_dir(), &skills, enabled)
    {
        for (id, previous) in &changed {
            let _ = manager.integrations.set_enabled(id, *previous);
        }
        return Err(error);
    }
    Ok(())
}
fn page_offset(cursor: Option<&str>) -> Result<usize, String> {
    let offset = cursor
        .map(|s| {
            s.parse::<usize>()
                .map_err(|_| "Invalid marketplace page cursor".to_string())
        })
        .transpose()
        .map(|offset| offset.unwrap_or(0))?;
    if offset > 32 * MAX_ENTRIES {
        return Err("Invalid marketplace page cursor".into());
    }
    Ok(offset)
}
pub async fn entries(
    data_dir: &Path,
    entry_kind: &str,
    query: &str,
    source_id: Option<&str>,
    cursor: Option<&str>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    entries_page(data_dir, entry_kind, query, source_id, cursor, 40, cancel).await
}

/// Compact static pages for agent discovery; live registries retain their own cursors.
pub(crate) async fn plugin_search_page(
    data_dir: &Path,
    query: &str,
    source_id: &str,
    cursor: Option<&str>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    entries_page(
        data_dir,
        "plugins",
        query,
        Some(source_id),
        cursor,
        8,
        cancel,
    )
    .await
}

async fn entries_page(
    data_dir: &Path,
    entry_kind: &str,
    query: &str,
    source_id: Option<&str>,
    cursor: Option<&str>,
    page_size: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    if !kind(entry_kind) || query.len() > 512 {
        return Err("Choose a marketplace content type and a shorter search".into());
    }
    let store = read(data_dir)?;
    let sources = store
        .sources
        .into_iter()
        .filter(|s| {
            s.public.kind == entry_kind
                && s.public.enabled
                && source_id.is_none_or(|id| id == s.public.id)
        })
        .collect::<Vec<_>>();
    if sources.is_empty() {
        return Ok(json!({"entries":[],"nextCursor":null}));
    }
    // Live providers own their paging cursor; a selected source avoids mixing
    // incompatible cursors across independently paginated services.
    if let Some(source) = sources
        .iter()
        .find(|s| matches!(s.public.format.as_str(), "huggingface" | "mcp-registry"))
    {
        if source_id.is_some() {
            return live_entries(data_dir, &source.public, query, cursor, cancel).await;
        }
    }
    let source_priority = sources.iter().enumerate().map(|(index, source)| (source.public.id.clone(), index)).collect::<BTreeMap<_, _>>();
    let terms = query.to_lowercase();
    let mut values = vec![];
    for source in sources {
        let source = if refresh_due(&source, chrono::Utc::now()) && !matches!(source.public.format.as_str(), "huggingface" | "mcp-registry") {
            let _ = refresh_with_policy(data_dir, &source.public.id, cancel, false).await;
            read(data_dir)?.sources.into_iter().find(|current| current.public.id == source.public.id).unwrap_or(source)
        } else { source };
        if source.public.kind != entry_kind || !source.public.enabled { continue; }
        values.extend(
            source
                .entries
                .into_iter()
                .filter(|entry| {
                    terms.is_empty()
                        || format!(
                            "{} {} {}",
                            entry.public.id, entry.public.name, entry.public.description
                        )
                        .to_lowercase()
                        .contains(&terms)
                })
                .map(|entry| entry.public),
        );
    }
    values.sort_by(|a, b| {
        source_priority.get(&a.source_id).copied().unwrap_or(usize::MAX).cmp(&source_priority.get(&b.source_id).copied().unwrap_or(usize::MAX),
            )
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.id.cmp(&b.id))
    });
    let offset = page_offset(cursor)?;
    let next = (offset + page_size < values.len()).then(|| (offset + page_size).to_string());
    let receipts = read(data_dir)?.receipts;
    let values = values
        .into_iter()
        .skip(offset)
        .take(page_size)
        .map(|mut entry| {
            installed(data_dir, &mut entry, &receipts);
            listing_entry(entry)
        })
        .collect::<Vec<_>>();
    Ok(json!({"entries":values,"nextCursor":next}))
}
async fn live_entries(
    data_dir: &Path,
    source: &MarketplaceSource,
    query: &str,
    cursor: Option<&str>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    let (mut entries, next) = if source.format == "mcp-registry" {
        let page = crate::integration_catalog::search(query, cursor, cancel).await?;
        let mut entries = vec![];
        for record in page["entries"].as_array().into_iter().flatten() {
            let id = value_string(record, "id");
            let mut public = new_entry(
                source,
                id,
                value_string(record, "name"),
                value_string(record, "description"),
            );
            public.version = value_string(record, "version").into();
            public.website = value_string(record, "website").into();
            public.compatible = record["supported"] == true && record["requiresManualArguments"] != true;
            public.setup_notes = value_string(record, "setupNotes").into();
            public.review = record.clone();
            entries.push(finish(
                public,
                json!({"type":"registry","integration":record}),
            )?);
        }
        (entries, page["nextCursor"].clone())
    } else {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "Cannot initialize model discovery")?;
        let page = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),page=crate::downloads::search(&client,query,cursor)=>page?};
        let mut entries = vec![];
        for record in page["models"].as_array().into_iter().flatten() {
            let id = value_string(record, "id");
            if crate::downloads::validate_repo(id).is_err() {
                continue;
            }
            let mut public = new_entry(source, id, id, "");
            public.compatible = true;
            public.website = format!("https://huggingface.co/{id}");
            public.setup_notes =
                "Choose a GGUF file from this repository before downloading.".into();
            public.review =
                json!({"repository":id,"downloads":record["downloads"],"likes":record["likes"]});
            let package = if record["kind"] == "image" {
                image_repository_entry(&mut public, id)?
            } else {
                json!({"type":"huggingface","repo":id})
            };
            entries.push(finish(public, package)?);
        }
        (entries, page["nextCursor"].clone())
    };
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    let saved = store
        .sources
        .iter_mut()
        .find(|s| s.public.id == source.id && s.public.enabled)
        .ok_or("Marketplace no longer enabled")?;
    for entry in &entries {
        saved.entries.retain(|e| e.public.id != entry.public.id);
        saved.entries.push(entry.clone());
    }
    if saved.entries.len() > MAX_ENTRIES {
        saved.entries.drain(..saved.entries.len() - MAX_ENTRIES);
    }
    saved.public.entry_count = saved.entries.len();
    saved.presentation_schema = PRESENTATION_SCHEMA;
    saved.last_checked = Some(chrono::Utc::now().to_rfc3339());
    saved.refresh_failures = 0;
    saved.public.last_refreshed = Some(chrono::Utc::now().to_rfc3339());
    saved.public.status = "ready".into();
    saved.public.error = None;
    write(data_dir, &store)?;
    for entry in &mut entries {
        installed(data_dir, &mut entry.public, &store.receipts);
    }
    Ok(
        json!({"entries":entries.into_iter().map(|entry|listing_entry(entry.public)).collect::<Vec<_>>(),"nextCursor":next}),
    )
}
/// Resolve an approved installed revision independently of later catalog refreshes.
pub(crate) fn installed_plugin_revision(
    data: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
) -> Result<Option<MarketplaceEntry>, String> {
    let store = read(data)?;
    let Some(receipt) = store.receipts.iter().find(|receipt| {
        receipt.source_id == source_id
            && receipt.entry_id == entry_id
            && receipt.revision == revision
    }) else {
        return Ok(None);
    };
    let Some(mut entry) = receipt_entry(&store, receipt).filter(|entry| entry.kind == "plugins")
    else {
        return Ok(None);
    };
    installed(data, &mut entry, &store.receipts);
    Ok(entry.installed.then(|| listing_entry(entry)))
}

/// Uninstalled discoveries must still match an enabled subscription's revision.
pub(crate) fn reviewed_plugin(
    data: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
) -> Result<MarketplaceEntry, String> {
    let store = read(data)?;
    let source = store
        .sources
        .iter()
        .find(|source| {
            source.public.id == source_id
                && source.public.enabled
                && source.public.kind == "plugins"
        })
        .ok_or("Enable this plugin marketplace before reviewing its packages")?;
    let cached = source
        .entries
        .iter()
        .find(|entry| entry.public.id == entry_id)
        .ok_or("This plugin is no longer available. Search its marketplace again.")?;
    if cached.public.revision != revision {
        return Err(
            "This plugin changed. Search its marketplace again before reviewing it.".into(),
        );
    }
    let mut entry = cached.public.clone();
    installed(data, &mut entry, &store.receipts);
    Ok(listing_entry(entry))
}
fn selected(
    data_dir: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
) -> Result<CachedEntry, String> {
    let store = read(data_dir)?;
    let source = store
        .sources
        .iter()
        .find(|s| s.public.id == source_id && s.public.enabled)
        .ok_or("Enable this marketplace before installing from it")?;
    let entry = source
        .entries
        .iter()
        .find(|e| e.public.id == entry_id)
        .ok_or("Refresh the marketplace and select the entry again")?;
    if !sha256(revision) || entry.public.revision != revision {
        return Err(
            "This marketplace entry changed. Review its current package before installing.".into(),
        );
    }
    if !entry.public.compatible {
        return Err(entry.public.setup_notes.clone());
    }
    let mut public = entry.public.clone();
    installed(data_dir, &mut public, &store.receipts);
    if public.installed {
        return Err(
            "This item is already installed. Manage its existing installation instead.".into(),
        );
    }
    Ok(entry.clone())
}
pub fn prepare_model(
    data_dir: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
) -> Result<Value, String> {
    let entry = selected(data_dir, source_id, entry_id, revision)?;
    if entry.public.image_repository.is_some() {
        return Err("Open the image model details to choose and verify its required files.".into());
    }
    if entry.public.kind != "models" || entry.package["type"] != "model" {
        return Err("Choose a downloadable GGUF file from this marketplace".into());
    }
    let model = &entry.package["model"];
    Ok(
        json!({"kind":"modelDownload","url":model["url"],"sha256":model["sha256"],"fileName":model["fileName"],"sizeBytes":model["sizeBytes"],"sourceId":source_id,"entryId":entry_id,"name":entry.public.name,"revision":revision}),
    )
}

pub fn review_skill(
    data_dir: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
) -> Result<Value, String> {
    let entry = selected(data_dir, source_id, entry_id, revision)?;
    if entry.public.kind != "skills" {
        return Err("Choose a skill package".into());
    }
    serde_json::to_value(entry.public).map_err(|_| "Cannot prepare skill review".into())
}
fn package_tree_hash(root: &Path) -> Result<String, String> {
    let mut files = vec![];
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .max_depth(20)
    {
        let entry = entry.map_err(|_| "Cannot inspect the package")?;
        if entry.file_type().is_symlink() {
            return Err("Packages cannot contain symbolic links".into());
        }
        if entry.depth() == 20
            && entry.file_type().is_dir()
            && fs::read_dir(entry.path())
                .map_err(|_| "Cannot inspect package folders")?
                .next()
                .is_some()
        {
            return Err("Package nesting exceeds its limit".into());
        }
        if entry.file_type().is_file() {
            if entry.path() == root.join(".hstudio-package.json") {
                continue;
            }
            files.push(entry.path().to_path_buf());
        } else if !entry.file_type().is_dir() {
            return Err("Packages may contain only regular files and folders".into());
        }
        if files.len() > 2048 {
            return Err("Package contains too many files".into());
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    let mut total = 0usize;
    for file in files {
        let bytes = read_small(&file, 8 * 1024 * 1024)?;
        total += bytes.len();
        if total > 32 * 1024 * 1024 {
            return Err("Package exceeds its expanded size limit".into());
        }
        let path = file
            .strip_prefix(root)
            .map_err(|_| "Invalid package path")?
            .to_string_lossy()
            .replace('\\', "/");
        hash.update((path.len() as u64).to_le_bytes());
        hash.update(path.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn unpack(bytes: &[u8], stage: &Path, package: &Value) -> Result<(), String> {
    let github = package["type"] == "github";
    let prefix = package["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(relative)
        .transpose()?
        .unwrap_or_default();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "The package is not a valid ZIP archive")?;
    if zip.len() > 25000 {
        return Err("Package archive contains too many records".into());
    }
    let mut count = 0usize;
    let mut expanded = 0u64;
    for index in 0..zip.len() {
        let mut file = zip
            .by_index(index)
            .map_err(|_| "Cannot read the package archive")?;
        let path = file
            .enclosed_name()
            .ok_or("Package archive contains an unsafe path")?;
        let path = path.to_string_lossy().replace('\\', "/");
        let path = if github {
            path.split_once('/').map(|(_, rest)| rest).unwrap_or("")
        } else {
            &path
        };
        if path.is_empty() {
            continue;
        }
        let path = relative(path)?;
        let notice = github
            && !path.contains('/')
            && matches!(
                path.to_ascii_uppercase().as_str(),
                "LICENSE" | "LICENSE.TXT" | "LICENSE.MD" | "NOTICE" | "NOTICE.TXT"
            );
        let notice_path;
        let relative = if notice {
            notice_path = format!(".hstudio-source-notices/{path}");
            &notice_path
        } else if prefix.is_empty() {
            path.as_str()
        } else if path == prefix {
            continue;
        } else {
            let Some(path) = path.strip_prefix(&format!("{prefix}/")) else {
                continue;
            };
            path
        };
        if relative.is_empty() {
            continue;
        }
        let relative = self::relative(relative)?;
        let destination = stage.join(&relative);
        if file
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("Package archives cannot contain symbolic links".into());
        }
        count += 1;
        let declared_size = file.size();
        expanded = expanded
            .checked_add(declared_size)
            .ok_or("Package exceeds its size limit")?;
        if count > 2048 || expanded > 32 * 1024 * 1024 || file.size() > 8 * 1024 * 1024 {
            return Err(
                "Package exceeds its limits (2,048 files, 32 MiB expanded, 8 MiB per file)".into(),
            );
        }
        if file.is_dir() {
            crate::agent_providers::private_directory(&destination)?;
            continue;
        }
        crate::agent_providers::private_directory(
            destination.parent().ok_or("Invalid archive path")?,
        )?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if file.unix_mode().unwrap_or(0) & 0o111 != 0 {
                0o700
            } else {
                0o600
            });
        }
        let mut output = options
            .open(&destination)
            .map_err(|_| "Cannot extract a package file")?;
        let copied = std::io::copy(
            &mut std::io::Read::by_ref(&mut file).take(8 * 1024 * 1024 + 1),
            &mut output,
        )
        .map_err(|_| "Cannot extract the package")?;
        if copied > 8 * 1024 * 1024 {
            return Err("Package file exceeds its size limit".into());
        }
        expanded = expanded - declared_size + copied;
        if expanded > 32 * 1024 * 1024 {
            return Err("Package expanded beyond its size limit".into());
        }
        crate::agent_providers::protect_path(&destination, false)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if file.unix_mode().unwrap_or(0) & 0o111 != 0 {
                fs::set_permissions(&destination, fs::Permissions::from_mode(0o700))
                    .map_err(|_| "Cannot preserve package script permissions")?;
            }
        }
    }
    if count == 0 {
        return Err("The archive does not contain the selected package directory".into());
    }
    Ok(())
}
fn copy_local(source: &Path, target: &Path) -> Result<(), String> {
    let mut files = 0usize;
    let mut total = 0usize;
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .max_depth(20)
    {
        let entry = entry.map_err(|_| "Cannot inspect the complete local package")?;
        if entry.path() == source {
            continue;
        }
        if entry.file_type().is_symlink() {
            return Err("Local packages cannot contain symbolic links".into());
        }
        if entry.depth() == 20
            && entry.file_type().is_dir()
            && fs::read_dir(entry.path())
                .map_err(|_| "Cannot inspect package folders")?
                .next()
                .is_some()
        {
            return Err("Package nesting exceeds its limit".into());
        }
        let relative = entry
            .path()
            .strip_prefix(source)
            .map_err(|_| "Invalid package path")?;
        let destination = target.join(relative);
        if entry.file_type().is_dir() {
            crate::agent_providers::private_directory(&destination)?;
        } else if entry.file_type().is_file() {
            let bytes = read_small(entry.path(), 8 * 1024 * 1024)?;
            files += 1;
            total += bytes.len();
            if files > 2048 || total > 32 * 1024 * 1024 {
                return Err("Local package exceeds its size limit".into());
            }
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)
                .map_err(|_| "Cannot copy the local package")?;
            output
                .write_all(&bytes)
                .map_err(|_| "Cannot copy the local package")?;
            crate::agent_providers::protect_path(&destination, false)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if entry
                    .metadata()
                    .map_err(|_| "Cannot inspect package permissions")?
                    .permissions()
                    .mode()
                    & 0o111
                    != 0
                {
                    fs::set_permissions(destination, fs::Permissions::from_mode(0o700))
                        .map_err(|_| "Cannot preserve package script permissions")?;
                }
            }
        } else {
            return Err("Local packages may contain only regular files and folders".into());
        }
    }
    Ok(())
}
async fn fetch_github_package(
    package: &Value,
    stage: &Path,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let repo = value_string(package, "repo");
    let commit = value_string(package, "commit");
    let github = Github::parse(&format!("https://github.com/{repo}"))?
        .ok_or("Invalid GitHub package source")?;
    if commit.len() != 40
        || !commit.bytes().all(|b| b.is_ascii_hexdigit())
        || package["containsSymlinks"] == true
    {
        return Err("Invalid immutable GitHub package source".into());
    }
    let files = package["files"]
        .as_array()
        .ok_or("Refresh this marketplace to retrieve its package inventory")?;
    if files.is_empty() || files.len() > 2048 {
        return Err("GitHub package exceeds the 2,048-file installation limit".into());
    }
    let total = Arc::new(AtomicUsize::new(0));
    let mut workers = stream::iter(files.iter().cloned().map(|record| {
        let github = github.clone();
        let stage = stage.to_path_buf();
        let total = total.clone();
        let mut cancel = cancel.clone();
        let commit = commit.to_owned();
        async move {
            let source = relative(value_string(&record, "path"))?;
            let target = relative(value_string(&record, "relativePath"))?;
            let bytes =
                get_bytes(&github.raw(&commit, &source)?, 8 * 1024 * 1024, &mut cancel).await?;
            if total.fetch_add(bytes.len(), Ordering::SeqCst) + bytes.len() > 32 * 1024 * 1024 {
                return Err("GitHub package exceeds its 32 MiB size limit".into());
            }
            let destination = stage.join(target);
            crate::agent_providers::private_directory(
                destination.parent().ok_or("Invalid package file path")?,
            )?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)
                .map_err(|_| "Cannot write downloaded package file")?;
            file.write_all(&bytes)
                .map_err(|_| "Cannot save downloaded package file")?;
            crate::agent_providers::protect_path(&destination, false)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if record["executable"] == true {
                    fs::set_permissions(destination, fs::Permissions::from_mode(0o700))
                        .map_err(|_| "Cannot preserve package script permissions")?;
                }
            }
            Ok::<(), String>(())
        }
    }))
    .buffer_unordered(8);
    while let Some(result) = workers.next().await {
        result?;
    }
    Ok(())
}
async fn materialize(
    data_dir: &Path,
    entry: &CachedEntry,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Option<PathBuf>, String> {
    let package = &entry.package;
    let type_ = package["type"].as_str().unwrap_or("");
    if !matches!(type_, "github" | "archive" | "local") {
        return Ok(None);
    }
    let root = data_dir.join("marketplaces/packages");
    crate::agent_providers::private_directory(&root)?;
    let root = root
        .canonicalize()
        .map_err(|_| "The private package directory is unavailable")?;
    let target = root.join(format!(
        "{}-{}",
        digest(&json!([entry.public.source_id, entry.public.id]))?,
        &entry.public.revision[..16]
    ));
    if target.exists() {
        let marker: Value =
            serde_json::from_slice(&read_small(&target.join(".hstudio-package.json"), 2048)?)
                .map_err(|_| "Invalid installed package inventory")?;
        if marker["revision"] == entry.public.revision
            && marker["contentSha256"].as_str() == Some(package_tree_hash(&target)?.as_str())
        {
            return Ok(Some(target));
        }
        return Err(
            "The cached package was modified. Remove its cache before reinstalling.".into(),
        );
    }
    let stage = root.join(format!(".stage-{}", uuid::Uuid::new_v4()));
    crate::agent_providers::private_directory(&stage)?;
    let result = tokio::time::timeout(Duration::from_secs(120),async {
        if type_ == "local" {
            let root = Path::new(
                package["root"]
                    .as_str()
                    .ok_or("Invalid local package source")?,
            )
            .canonicalize()
            .map_err(|_| "The local package is unavailable")?;
            let source = local_file(&root, value_string(package, "path"))?;
            if let Some(expected) = package["contentSha256"].as_str() {
                if package_tree_hash(&source)? != expected {
                    return Err(
                        "The local package changed. Refresh the marketplace and review it again."
                            .into(),
                    );
                }
            }
            copy_local(&source, &stage)?;
        } else if type_ == "github" {
            fetch_github_package(package, &stage, cancel).await?;
        } else {
            let url = value_string(package, "url").to_string();
            let bytes = get_bytes(&url, MAX_PACKAGE, cancel).await?;
            if type_ == "archive"
                && format!("{:x}", Sha256::digest(&bytes))
                    != value_string(package, "sha256").to_ascii_lowercase()
            {
                return Err(
                    "Package SHA-256 checksum does not match its marketplace manifest".into(),
                );
            }
            unpack(&bytes, &stage, package)?;
        }
        if *cancel.borrow() {
            return Err("Cancelled".into());
        }
        selected(
            data_dir,
            &entry.public.source_id,
            &entry.public.id,
            &entry.public.revision,
        )?;
        let content_sha256=package_tree_hash(&stage)?;
        if type_=="local" && package["contentSha256"].as_str().is_some_and(|expected|expected!=content_sha256) {
            return Err("The local package changed during copying. Refresh the marketplace and review it again.".into());
        }
        let inventory =
            json!({"revision":entry.public.revision,"contentSha256":content_sha256});
        let marker = stage.join(".hstudio-package.json");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .map_err(|_| "Cannot write package inventory")?;
        file.write_all(inventory.to_string().as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| "Cannot save package inventory")?;
        // Windows cannot move the staged package while its inventory file is
        // still open. Release it before changing permissions and publishing.
        drop(file);
        crate::agent_providers::protect_path(&marker, false)?;
        fs::rename(&stage, &target)
            .map_err(|error| format!("Cannot commit the reviewed package: {error}"))?;
        Ok(target.clone())
    }).await.unwrap_or_else(|_|Err("Package download timed out. Try the installation again when the connection is stable.".into()));
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result.map(Some)
}
fn package_skill_paths(entry: &CachedEntry, package: &Path) -> Result<Vec<PathBuf>, String> {
    if entry.public.kind == "skills" {
        if !package.join("SKILL.md").is_file() {
            return Err("The selected skill package has no SKILL.md at its root".into());
        }
        return Ok(vec![package.to_path_buf()]);
    }
    let base = value_string(&entry.package, "path");
    let mut paths = vec![];
    for value in entry.package["skills"].as_array().into_iter().flatten() {
        let path = value.as_str().ok_or("Invalid skill path")?;
        let path = if entry.package["standard"] == true {
            path.strip_prefix(&format!("{base}/"))
                .ok_or("Invalid plugin skill path")?
        } else {
            path
        };
        paths.push(local_file(package, &relative(path)?)?);
    }
    Ok(paths)
}
fn record(data_dir: &Path, mut receipt: Receipt) -> Result<(), String> {
    let _gate = STORE_GATE
        .lock()
        .map_err(|_| "Marketplace storage unavailable")?;
    let mut store = read(data_dir)?;
    if receipt.entry.is_none() {
        receipt.entry = store
            .sources
            .iter()
            .find(|source| source.public.id == receipt.source_id)
            .and_then(|source| {
                source
                    .entries
                    .iter()
                    .find(|entry| entry.public.id == receipt.entry_id)
            })
            .map(|entry| listing_entry(entry.public.clone()));
    }
    store
        .receipts
        .retain(|r| r.source_id != receipt.source_id || r.entry_id != receipt.entry_id);
    if store.receipts.len() >= 512 {
        return Err("Remove an old installation before installing another package".into());
    }
    store.receipts.push(receipt);
    write(data_dir, &store)
}
fn remove_imported(data_dir: &Path, names: &[String]) {
    for name in names {
        if name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            let _ = fs::remove_dir_all(data_dir.join("agent/skills").join(name));
        }
    }
}
fn result(data_dir: &Path, receipt: &Receipt) -> Value {
    json!({"kind":"installed","sourceId":receipt.source_id,"entryId":receipt.entry_id,"integrationIds":receipt.integration_ids,"skillIds":receipt.skill_names.iter().filter_map(|name|skill_id(data_dir,name)).collect::<Vec<_>>()})
}
pub async fn install_skill(
    data_dir: &Path,
    source_id: &str,
    entry_id: &str,
    revision: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    let _install = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),guard=INSTALL_GATE.lock()=>guard};
    let entry = selected(data_dir, source_id, entry_id, revision)?;
    if entry.public.kind != "skills" {
        return Err("Choose a skill package".into());
    }
    let package = materialize(data_dir, &entry, cancel)
        .await?
        .ok_or("This skill has no installable package")?;
    let mut receipt = Receipt {
        source_id: source_id.into(),
        entry_id: entry_id.into(),
        revision: revision.into(),
        entry: Some(listing_entry(entry.public.clone())),
        package_path: Some(package.to_string_lossy().into()),
        ..Default::default()
    };
    let installation = (|| {
        for skill in package_skill_paths(&entry, &package)? {
            let name = crate::integration_skills::import(data_dir, &skill)?;
            receipt.skill_names.push(name.clone());
            receipt
                .skill_owners
                .push(mark_skill_owner(data_dir, &name, source_id, entry_id)?);
        }
        record(data_dir, receipt.clone())?;
        Ok(result(data_dir, &receipt))
    })();
    if installation.is_err() {
        remove_imported(data_dir, &receipt.skill_names);
        let _ = fs::remove_dir_all(package);
    }
    installation
}
fn substitute_package_roots(value: &str, root: &str, windows: bool) -> String {
    const MARKERS: [&str; 3] = ["${CLAUDE_PLUGIN_ROOT}", "${CODEX_PLUGIN_ROOT}", "${PLUGIN_ROOT}",
    ];
    let next_marker = |text: &str| {
        MARKERS.iter().filter_map(|marker| text.find(marker).map(|offset| (offset, marker.len()))).min_by_key(|(offset, _)| *offset)
    };
    let mut remaining = value;
    let mut result = String::new();
    while let Some((offset, length)) = next_marker(remaining) {
        result.push_str(&remaining[..offset]);
        result.push_str(root);
        remaining = &remaining[offset + length..];
        if windows {
            // canonicalize() returns Windows verbatim paths, where '/' is not
            // a separator. Normalize only the substituted path's suffix. A
            // Windows-invalid filename character terminates that fragment;
            // e.g. a subsequent https:// URL keeps its own slashes.
            let boundary = remaining.find(['<', '>', ':', '"', '|', '?', '*', '\0', '\r', '\n']).unwrap_or(remaining.len());
            let boundary = next_marker(remaining).map_or(boundary, |(offset, _)| boundary.min(offset));
            result.push_str(&remaining[..boundary].replace('/', "\\"));
            remaining = &remaining[boundary..];
        }
    }
    result.push_str(remaining);
    result
}
fn resolved_text(value: &str, package: Option<&Path>) -> Result<String, String> {
    let Some(package) = package else {
        if value.contains("PLUGIN_ROOT") {
            return Err("This command requires an installed plugin package".into());
        }
        if unresolved_setting(value) {
            return Err("This plugin needs environment configuration. Add its MCP connection manually using the reviewed settings.".into());
        }
        return Ok(value.into());
    };
    let root = package.to_string_lossy();
    let mut result = substitute_package_roots(value, &root, cfg!(windows));
    if result.starts_with("./") {
        result = local_file(package, &relative(&result)?)?
            .to_string_lossy()
            .into();
    }
    if result.contains("${") {
        return Err("This plugin needs environment configuration. Add its MCP connection manually using the reviewed settings.".into());
    }
    Ok(result)
}
fn integration_input(
    entry: &CachedEntry,
    name: &str,
    server: &Value,
    package: Option<&Path>,
) -> Result<crate::integrations::IntegrationInput, String> {
    let transport = if server["url"].is_string() {
        "http"
    } else {
        "stdio"
    };
    let mut args = vec![];
    for arg in server["args"].as_array().into_iter().flatten() {
        args.push(resolved_text(
            arg.as_str().ok_or("Invalid plugin argument")?,
            package,
        )?);
    }
    let mut env = BTreeMap::new();
    for name in server["requiredEnvironment"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        env.insert(name.to_owned(), String::new());
    }
    for (name, value) in server["env"].as_object().into_iter().flatten() {
        env.insert(
            name.clone(),
            resolved_text(value.as_str().ok_or("Invalid plugin environment")?, package)?,
        );
    }
    let mut headers = BTreeMap::new();
    for name in server["requiredHeaders"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        headers.insert(name.to_owned(), String::new());
    }
    for (name, value) in server["headers"].as_object().into_iter().flatten() {
        headers.insert(
            name.clone(),
            resolved_text(value.as_str().ok_or("Invalid plugin header")?, package)?,
        );
    }
    let cwd = if transport == "stdio" {
        if let Some(package) = package {
            let package = package.canonicalize().map_err(|_| "The installed plugin package is unavailable")?;
            let requested = resolved_text(server["cwd"].as_str().unwrap_or("."), Some(&package))?;
            let requested = Path::new(&requested);
            let requested = if requested.is_absolute() {
                requested.strip_prefix(&package).map_err(|_| "Plugin working directories must remain inside their package")?
            } else { requested };
            Some(
                if requested.as_os_str().is_empty() || requested == Path::new(".") {
                    package
                } else {
                    let path = requested.components().map(|component| match component {
                        std::path::Component::Normal(part) => {
                                Ok(part.to_string_lossy().into_owned())
                            }
                            _ => Err("Plugin working directories must remain inside their package"),
                    }).collect::<Result<Vec<_>, _>>()?.join("/");
                    local_file(&package, &path)?
                }
                .to_string_lossy()
                .into(),
            )
        } else {
            None
        }
    } else {
        None
    };
    Ok(crate::integrations::IntegrationInput {
        icon: entry.public.icon.clone(),
        id: None,
        catalog_id: Some(format!(
            "marketplace:{}:{}",
            entry.public.source_id,
            digest(&json!([entry.public.id, name]))?
        )),
        name: bounded(
            &format!(
                "{} — {}",
                bounded(&entry.public.name, 90),
                bounded(name, 30)
            ),
            120,
        ),
        description: bounded(&entry.public.description, 1000),
        transport: transport.into(),
        command: resolved_text(server["command"].as_str().unwrap_or(""), package)?,
        args,
        cwd,
        url: server["url"].as_str().unwrap_or("").into(),
        enabled: true,
        secret: None,
        env: Some(env),
        headers: Some(headers),
    })
}
pub async fn install(
    manager: Arc<AgentManager>,
    source_id: &str,
    entry_id: &str,
    revision: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    let entry = selected(manager.data_dir(), source_id, entry_id, revision)?;
    if entry.public.kind == "models" {
        return prepare_model(manager.data_dir(), source_id, entry_id, revision);
    }
    if entry.public.kind == "skills" {
        return install_skill(manager.data_dir(), source_id, entry_id, revision, cancel).await;
    }
    let _install = tokio::select! {_=cancel.changed()=>return Err("Cancelled".into()),guard=INSTALL_GATE.lock()=>guard};
    let entry = selected(manager.data_dir(), source_id, entry_id, revision)?;
    let package = materialize(manager.data_dir(), &entry, cancel).await?;
    let mut receipt = Receipt {
        source_id: source_id.into(),
        entry_id: entry_id.into(),
        revision: revision.into(),
        entry: Some(listing_entry(entry.public.clone())),
        package_path: package.as_ref().map(|p| p.to_string_lossy().into()),
        ..Default::default()
    };
    let installation = (|| {
        if entry.package["type"] == "registry" {
            let record = &entry.package["integration"];
            let mut server = record.clone();
            if record["transport"] == "http" {
                server["type"] = json!("http");
            }
            let input = integration_input(&entry, &entry.public.name, &server, None)?;
            let created = manager.integrations.save(input)?;
            receipt.integration_ids.push(created.id);
        } else {
            if let Some(package) = &package {
                for skill in package_skill_paths(&entry, package)? {
                    let name = crate::integration_skills::import(manager.data_dir(), &skill)?;
                    receipt.skill_names.push(name.clone());
                    receipt.skill_owners.push(mark_skill_owner(
                        manager.data_dir(),
                        &name,
                        source_id,
                        entry_id,
                    )?);
                }
            }
            for (name, server) in entry.package["mcpServers"]
                .as_object()
                .into_iter()
                .flatten()
            {
                let input = integration_input(&entry, name, server, package.as_deref())?;
                let created = manager.integrations.save(input)?;
                receipt.integration_ids.push(created.id);
            }
        }
        if receipt.skill_names.is_empty() && receipt.integration_ids.is_empty() {
            return Err("This package contains no installable portable features".into());
        }
        record(manager.data_dir(), receipt.clone())?;
        Ok(result(manager.data_dir(), &receipt))
    })();
    if installation.is_err() {
        for id in &receipt.integration_ids {
            let _ = manager.integrations.delete(id);
        }
        remove_imported(manager.data_dir(), &receipt.skill_names);
        if let Some(package) = package {
            let _ = fs::remove_dir_all(package);
        }
    }
    installation
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_order_is_per_kind_validated_and_preserves_the_latest_records() {
        let root = fixture();
        let (data, first) = own_source(&root, "plugins", json!([]));
        let second_root = root.join("second");
        fs::create_dir_all(&second_root).unwrap();
        fs::write(
            second_root.join("marketplace.json"),
            json!({"schemaVersion":1,"entries":[]}).to_string(),
        )
        .unwrap();
        let second = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Second".into(),
                kind: "plugins".into(),
                location: second_root.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        let other_kind = list(&data)
            .unwrap()
            .into_iter()
            .filter(|source| source.kind != "plugins")
            .map(|source| source.id)
            .collect::<Vec<_>>();
        let mut ids = list(&data)
            .unwrap()
            .into_iter()
            .filter(|source| source.kind == "plugins")
            .map(|source| source.id)
            .collect::<Vec<_>>();
        ids.reverse();
        // A UI may have loaded the list before another operation updated a record.
        save(
            &data,
            MarketplaceInput {
                id: Some(first.id.clone()),
                name: "Edited since the list opened".into(),
                kind: first.kind,
                location: first.location,
                enabled: false,
            },
        )
        .unwrap();
        let ordered = reorder(&data, "plugins", &ids).unwrap();
        assert_eq!(
            ordered
                .iter()
                .filter(|source| source.kind == "plugins")
                .map(|source| source.id.clone())
                .collect::<Vec<_>>(),
            ids
        );
        assert_eq!(
            ordered
                .iter()
                .filter(|source| source.kind != "plugins")
                .map(|source| source.id.clone())
                .collect::<Vec<_>>(),
            other_kind
        );
        let updated = ordered.iter().find(|source| source.id == first.id).unwrap();
        assert_eq!(updated.name, "Edited since the list opened");
        assert!(!updated.enabled);
        assert_eq!(
            list(&data)
                .unwrap()
                .iter()
                .map(|source| source.id.clone())
                .collect::<Vec<_>>(),
            ordered
                .iter()
                .map(|source| source.id.clone())
                .collect::<Vec<_>>()
        );
        let unchanged = fs::read(data.join("marketplaces/sources.json")).unwrap();
        let mut duplicate = ids.clone();
        duplicate[0] = duplicate[1].clone();
        for invalid in [
            duplicate,
            ids[..ids.len() - 1].to_vec(),
            vec![second.id.clone(), "foreign-id".into()],
        ] {
            assert!(reorder(&data, "plugins", &invalid).is_err());
            assert_eq!(
                fs::read(data.join("marketplaces/sources.json")).unwrap(),
                unchanged
            );
        }
        // An old reorder request must not drop a source added in the meantime.
        let third_root = root.join("third");
        fs::create_dir_all(&third_root).unwrap();
        fs::write(
            third_root.join("marketplace.json"),
            "{\"schemaVersion\":1,\"entries\":[]}",
        )
        .unwrap();
        let third = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Third".into(),
                kind: "plugins".into(),
                location: third_root.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        assert!(reorder(&data, "plugins", &ids)
            .err()
            .unwrap()
            .contains("list changed"));
        assert!(list(&data)
            .unwrap()
            .iter()
            .any(|source| source.id == third.id));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn concurrent_reordering_and_source_edits_do_not_overwrite_each_other() {
        let root = fixture();
        let (data, source) = own_source(&root, "skills", json!([]));
        let mut ids = list(&data)
            .unwrap()
            .into_iter()
            .filter(|source| source.kind == "skills")
            .map(|source| source.id)
            .collect::<Vec<_>>();
        ids.reverse();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let reorder_data = data.clone();
        let reorder_barrier = barrier.clone();
        let reorder_thread = std::thread::spawn(move || {
            reorder_barrier.wait();
            for _ in 0..20 {
                reorder(&reorder_data, "skills", &ids).unwrap();
            }
            ids
        });
        barrier.wait();
        for index in 0..20 {
            save(
                &data,
                MarketplaceInput {
                    id: Some(source.id.clone()),
                    name: format!("Latest {index}"),
                    kind: source.kind.clone(),
                    location: source.location.clone(),
                    enabled: index % 2 == 0,
                },
            )
            .unwrap();
        }
        let ids = reorder_thread.join().unwrap();
        let current = list(&data).unwrap();
        assert_eq!(
            current
                .iter()
                .filter(|source| source.kind == "skills")
                .map(|source| source.id.clone())
                .collect::<Vec<_>>(),
            ids
        );
        let edited = current.iter().find(|value| value.id == source.id).unwrap();
        assert_eq!(edited.name, "Latest 19");
        assert!(!edited.enabled);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn passive_refresh_uses_expiry_and_persisted_error_backoff() {
        let now = chrono::Utc::now();
        let mut source = defaults().remove(0);
        source.public.enabled = true;
        source.public.status = "ready".into();
        source.presentation_schema = PRESENTATION_SCHEMA;
        source.public.last_refreshed = Some(now.to_rfc3339());
        assert!(!refresh_due(&source, now));
        assert!(refresh_due(&source, now + chrono::Duration::minutes(15)));
        source.presentation_schema = 0;
        assert!(refresh_due(&source, now));
        source.public.status = "error".into();
        source.last_checked = Some(now.to_rfc3339());
        source.refresh_failures = 1;
        assert!(!refresh_due(&source, now + chrono::Duration::seconds(14)));
        assert!(refresh_due(&source, now + chrono::Duration::seconds(15)));
        source.refresh_failures = 6;
        assert!(!refresh_due(&source, now + chrono::Duration::seconds(299)));
        assert!(refresh_due(&source, now + chrono::Duration::seconds(300)));
        assert!(
            refresh_due(&source, now - chrono::Duration::seconds(1)),
            "clock corrections must not postpone checks indefinitely"
        );
        source.public.enabled = false;
        assert!(!refresh_due(&source, now + chrono::Duration::days(1)));
    }
    #[tokio::test]
    async fn discovery_search_obeys_source_order_and_failed_auto_checks_keep_the_cache() {
        let root = fixture();
        let (data, first) = own_source(
            &root,
            "plugins",
            json!([{"id":"first","name":"Shared Z","mcpServers":{"one":{"type":"http","url":"https://example.com/mcp"}}}]),
        );
        for builtin in list(&data)
            .unwrap()
            .into_iter()
            .filter(|source| source.builtin)
        {
            save(
                &data,
                MarketplaceInput {
                    id: Some(builtin.id),
                    name: builtin.name,
                    kind: builtin.kind,
                    location: builtin.location,
                    enabled: false,
                },
            )
            .unwrap();
        }
        let second_root = root.join("second");
        fs::create_dir_all(&second_root).unwrap();
        fs::write(second_root.join("marketplace.json"),json!({"schemaVersion":1,"entries":[{"id":"second","name":"Shared A","mcpServers":{"two":{"type":"http","url":"https://example.com/mcp"}}}]}).to_string()).unwrap();
        let second = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Second".into(),
                kind: "plugins".into(),
                location: second_root.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        sync_sources(&data, "plugins", &mut cancel).await.unwrap();
        let page = entries(&data, "plugins", "Shared", None, None, &mut cancel)
            .await
            .unwrap();
        assert_eq!(page["entries"][0]["sourceId"], first.id);
        assert_eq!(page["entries"][1]["sourceId"], second.id);
        let mut ids = list(&data)
            .unwrap()
            .into_iter()
            .filter(|source| source.kind == "plugins")
            .map(|source| source.id)
            .collect::<Vec<_>>();
        ids.reverse();
        reorder(&data, "plugins", &ids).unwrap();
        let page = entries(&data, "plugins", "Shared", None, None, &mut cancel)
            .await
            .unwrap();
        assert_eq!(page["entries"][0]["sourceId"], second.id);
        assert_eq!(page["entries"][1]["sourceId"], first.id);
        let mut store = read(&data).unwrap();
        store
            .sources
            .iter_mut()
            .find(|source| source.public.id == first.id)
            .unwrap()
            .public
            .last_refreshed =
            Some((chrono::Utc::now() - chrono::Duration::minutes(16)).to_rfc3339());
        write(&data, &store).unwrap();
        fs::write(root.join("source/marketplace.json"), "broken manifest").unwrap();
        sync_sources(&data, "plugins", &mut cancel).await.unwrap();
        let failed = read(&data)
            .unwrap()
            .sources
            .into_iter()
            .find(|source| source.public.id == first.id)
            .unwrap();
        assert_eq!(failed.public.status, "error");
        assert_eq!(failed.entries.len(), 1);
        let checked = failed.last_checked.clone();
        sync_sources(&data, "plugins", &mut cancel).await.unwrap();
        assert_eq!(
            read(&data)
                .unwrap()
                .sources
                .into_iter()
                .find(|source| source.public.id == first.id)
                .unwrap()
                .last_checked,
            checked,
            "background polls must respect retry backoff"
        );
        let page = entries(&data, "plugins", "Shared", None, None, &mut cancel)
            .await
            .unwrap();
        assert_eq!(
            page["entries"].as_array().unwrap().len(),
            2,
            "one unavailable source must not empty discovery"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn create_plugin_system_skill_recipe_is_installable_without_running_commands() {
        let guide = include_str!("../system-skills/create-plugin/references/package-format.md");
        let blocks = guide.split("```json\n").skip(1).map(|block| serde_json::from_str::<Value>(block.split("```").next().unwrap()).unwrap()).collect::<Vec<_>>();
        assert_eq!(blocks.len(), 2);
        let root = fixture();
        let source_root = root.join("source");
        let plugin_root = source_root.join("plugins/workspace-helper");
        fs::create_dir_all(source_root.join(".agents/plugins")).unwrap();
        fs::create_dir_all(plugin_root.join("skills/workspace-review")).unwrap();
        fs::write(source_root.join(".agents/plugins/marketplace.json"), blocks[0].to_string(),
        ).unwrap();
        fs::write(plugin_root.join("plugin.json"), blocks[1].to_string()).unwrap();
        fs::write(plugin_root.join("skills/workspace-review/SKILL.md"), "---\nname: workspace-review\ndescription: Review the current workspace\n---\nRead the project conventions and report findings.\n").unwrap();
        let data = root.join("data");
        let source = save(&data, MarketplaceInput {id: None, name: "Local workspace tools".into(), kind: "plugins".into(), location: source_root.to_string_lossy().into(), enabled: true,
            },
        ).unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let manager = Arc::new(AgentManager::new(&data).unwrap());
        let entry = detail(&manager, &source.id, "workspace-helper").unwrap();
        assert!(entry.compatible);
        assert_eq!(entry.name, "Workspace helper");
        let result = install(manager.clone(), &source.id, &entry.id, &entry.revision, &mut cancel,
        ).await.unwrap();
        assert_eq!(result["skillIds"].as_array().unwrap().len(), 1);
        assert!(manager.integrations.list().unwrap().is_empty());
        assert!(manager.skills_for_session(&crate::agent::AgentSession::draft()).iter().any(|skill| skill.name == "workspace-review"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn network_failures_abort_refresh_instead_of_disabling_individual_plugins() {
        let source = defaults().into_iter().find(|source| source.public.id == "openai-plugins").unwrap().public;
        for error in ["The marketplace host could not be resolved", "Marketplace DNS lookup timed out", "The marketplace could not be reached", "Marketplace download was interrupted", "Marketplace request returned HTTP 429", "Marketplace request returned HTTP 503", "Cancelled",
        ] {
            assert_eq!(plugin_catalog_result(&source, "sample", Err(error.into())).err().unwrap(), error);
        }
        let invalid = plugin_catalog_result(&source, "sample", Err("Plugin manifest is invalid".into())).unwrap();
        assert!(!invalid.public.compatible);
        assert_eq!(invalid.public.setup_notes, "Plugin manifest is invalid");
    }
    #[test]
    fn github_refresh_reuses_only_complete_current_schema_at_the_same_commit() {
        let mut cached = defaults().into_iter().find(|source| source.public.id == "openai-skills").unwrap();
        let commit = "a".repeat(40);
        cached.public.last_refreshed = Some("2026-11-04T00:00:00Z".into());
        cached.presentation_schema = PRESENTATION_SCHEMA;
        assert!(!reusable_git_catalog(&cached, &commit));
        cached.entries.push(finish(new_entry(&cached.public, "sample", "Sample", "A skill"), json!({"type":"github","commit":commit}),
            )
            .unwrap(),
        );
        assert!(reusable_git_catalog(&cached, &commit));
        assert!(!reusable_git_catalog(&cached, &"b".repeat(40)));
        cached.presentation_schema = 0;
        assert!(!reusable_git_catalog(&cached, &commit));
        cached.presentation_schema = PRESENTATION_SCHEMA;
        cached.entries.push(finish(new_entry(&cached.public, "other", "Other", "Another skill"), json!({"type":"github","commit":"b".repeat(40)}),
            )
            .unwrap(),
        );
        assert!(!reusable_git_catalog(&cached, &commit));
    }
    fn fixture() -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("hstudio-marketplaces-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn own_source(root: &Path, kind: &str, records: Value) -> (PathBuf, MarketplaceSource) {
        let repo = root.join("source");
        fs::create_dir_all(&repo).unwrap();
        fs::write(
            repo.join("marketplace.json"),
            json!({"schemaVersion":1,"entries":records}).to_string(),
        )
        .unwrap();
        let data = root.join("data");
        let source = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Fixture marketplace".into(),
                kind: kind.into(),
                location: repo.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        (data, source)
    }
    fn skill_repo(root: &Path) -> (PathBuf, MarketplaceSource) {
        let repo = root.join("source");
        fs::create_dir_all(repo.join("packages/fixture-skill/scripts")).unwrap();
        fs::write(repo.join("packages/fixture-skill/SKILL.md"),"---\nname: fixture-skill\ndescription: Inspect a bounded fixture\n---\nRead the fixture when asked.\n").unwrap();
        fs::write(
            repo.join("packages/fixture-skill/LICENSE.txt"),
            "Fixture license",
        )
        .unwrap();
        fs::write(
            repo.join("packages/fixture-skill/scripts/setup.sh"),
            "touch SHOULD_NOT_RUN\n",
        )
        .unwrap();
        own_source(
            root,
            "skills",
            json!([{"id":"fixture","name":"Fixture skill","kind":"skills","package":{"path":"packages/fixture-skill"}}]),
        )
    }
    #[test]
    fn sources_are_private_persistent_and_builtin_adapter_settings_stay_intact() {
        let root = fixture();
        let (data, source) = own_source(&root, "models", json!([]));
        let list_ = list(&data).unwrap();
        assert!(list_.iter().any(|s| s.id == source.id));
        let builtin = list_.into_iter().find(|s| s.id == "mcp-registry").unwrap();
        let changed = save(
            &data,
            MarketplaceInput {
                id: Some(builtin.id.clone()),
                name: builtin.name,
                kind: builtin.kind,
                location: builtin.location,
                enabled: false,
            },
        )
        .unwrap();
        assert_eq!(changed.format, "mcp-registry");
        assert!(!changed.enabled);
        assert!(remove(&data, &builtin.id).is_err());
        remove(&data, &source.id).unwrap();
        assert!(!list(&data).unwrap().iter().any(|s| s.id == source.id));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(data.join("marketplaces/sources.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn public_downloads_reject_private_addresses_url_credentials_and_unsafe_paths() {
        for value in [
            "http://example.com/file.zip",
            "https://127.0.0.1/file.zip",
            "https://[::1]/a",
            "https://100.90.0.1/a",
            "https://192.168.1.2/a",
            "https://user:password@example.com/a",
            "https://example.com/a?token=private",
        ] {
            assert!(public_url(value).is_err(), "{value}");
        }
        assert!(public_url("https://example.com/a.zip?version=1").is_ok());
        for path in [
            "../outside",
            "./../outside",
            "/absolute",
            "C:\\outside",
            "folder/../../outside",
            "folder:stream",
            "\\\\host\\share",
        ] {
            assert!(relative(path).is_err(), "{path}");
        }
        assert_eq!(relative("./packages/skill").unwrap(), "packages/skill");
    }
    #[tokio::test]
    async fn model_manifests_produce_review_bound_queue_descriptors() {
        let root = fixture();
        let (data, source) = own_source(
            &root,
            "models",
            json!([{"id":"small-model","kind":"models","name":"Small model","model":{"url":"https://example.com/small.gguf","sha256":"ab".repeat(32),"fileName":"small.gguf","sizeBytes":4096}}]),
        );
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let page = entries(&data, "models", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        let entry = &page["entries"][0];
        let descriptor = prepare_model(
            &data,
            &source.id,
            "small-model",
            entry["revision"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(descriptor["kind"], "modelDownload");
        assert_eq!(descriptor["fileName"], "small.gguf");
        assert!(prepare_model(&data, &source.id, "small-model", &"00".repeat(32)).is_err());
        assert!(own_manifest(&source,&json!({"schemaVersion":1,"entries":[{"id":"bad","name":"Bad","kind":"models","model":{"url":"https://example.com/a.gguf","fileName":"a.gguf"}}]}),None).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn image_marketplace_references_require_repository_review() {
        let root = fixture();
        let model = |metadata: Value| json!({"id":"image","kind":"models","name":"Image model","model":metadata});
        let (data, source) = own_source(
            &root,
            "models",
            json!([model(json!({"imageRepository":"publisher/model"}))]),
        );
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let page = entries(&data, "models", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        let entry = &page["entries"][0];
        assert_eq!(entry["imageRepository"], "publisher/model");
        assert!(prepare_model(
            &data,
            &source.id,
            "image",
            entry["revision"].as_str().unwrap()
        )
        .unwrap_err()
        .contains("required files"));
        for metadata in [
            json!({"imageRepository":"https://example.com/image"}),
            json!({"imageRepository":"publisher/model","url":"https://example.com/image.gguf"}),
        ] {
            assert!(own_manifest(
                &source,
                &json!({"schemaVersion":1,"entries":[model(metadata)]}),
                None
            )
            .is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn reviewed_skill_install_preserves_supporting_files_without_running_scripts_and_can_be_reinstalled(
    ) {
        let root = fixture();
        let (data, source) = skill_repo(&root);
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let page = entries(
            &data,
            "skills",
            "Fixture",
            Some(&source.id),
            None,
            &mut cancel,
        )
        .await
        .unwrap();
        let revision = page["entries"][0]["revision"].as_str().unwrap();
        let installed_ = install_skill(&data, &source.id, "fixture", revision, &mut cancel)
            .await
            .unwrap();
        assert_eq!(installed_["skillIds"].as_array().unwrap().len(), 1);
        assert!(data
            .join("agent/skills/fixture-skill/LICENSE.txt")
            .is_file());
        assert!(data
            .join("agent/skills/fixture-skill/scripts/setup.sh")
            .is_file());
        assert!(!root.join("SHOULD_NOT_RUN").exists());
        let page = entries(&data, "skills", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        assert_eq!(page["entries"][0]["installed"], true);
        assert!(
            install_skill(&data, &source.id, "fixture", revision, &mut cancel)
                .await
                .is_err()
        );
        fs::remove_dir_all(data.join("agent/skills/fixture-skill")).unwrap();
        install_skill(&data, &source.id, "fixture", revision, &mut cancel)
            .await
            .unwrap();
        remove(&data, &source.id).unwrap();
        assert!(data.join("agent/skills/fixture-skill/SKILL.md").is_file());
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn local_package_changes_require_a_new_review_and_disabled_sources_cannot_install() {
        let root = fixture();
        let (data, source) = skill_repo(&root);
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let page = entries(&data, "skills", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        let revision = page["entries"][0]["revision"].as_str().unwrap().to_string();
        fs::write(
            root.join("source/packages/fixture-skill/LICENSE.txt"),
            "Changed license",
        )
        .unwrap();
        assert!(
            install_skill(&data, &source.id, "fixture", &revision, &mut cancel)
                .await
                .unwrap_err()
                .contains("changed")
        );
        assert!(!data.join("agent/skills/fixture-skill").exists());
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let page = entries(&data, "skills", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        assert_ne!(page["entries"][0]["revision"], revision);
        let new_revision = page["entries"][0]["revision"].as_str().unwrap();
        save(
            &data,
            MarketplaceInput {
                id: Some(source.id.clone()),
                name: source.name,
                kind: source.kind,
                location: source.location,
                enabled: false,
            },
        )
        .unwrap();
        assert!(review_skill(&data, &source.id, "fixture", new_revision).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn portable_packages_retain_identity_and_uninstall_only_receipt_owned_nodes() {
        let root = fixture();
        let repo = root.join("repo");
        let plugin = repo.join("plugins/portable");
        fs::create_dir_all(repo.join(".agents/plugins")).unwrap();
        fs::create_dir_all(plugin.join(".codex-plugin")).unwrap();
        fs::write(repo.join(".agents/plugins/marketplace.json"),json!({"plugins":[{"name":"portable","source":{"source":"local","path":"./plugins/portable"}}]}).to_string()).unwrap();
        fs::write(plugin.join("plugin.json"),json!({"name":"canonical-name","description":"Canonical description","version":"2.0.0","extensions":{"com.openai":{"apps":"./.app.json","interface":{"displayName":"Portable identity","developerName":"Fixture team","category":"Productivity","websiteURL":"https://example.com","capabilities":["Read"]}}}}).to_string()).unwrap();
        fs::write(plugin.join(".codex-plugin/plugin.json"),json!({"name":"wrong-overlay-name","interface":{"displayName":"Wrong old overlay","privacyPolicyURL":"https://example.com/wrong"},"mcpServers":{"wrong":{"url":"https://example.com/ignored"}}}).to_string()).unwrap();
        fs::write(plugin.join("mcp.json"),json!({"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"actual":{"type":"streamable-http","url":"https://example.com/mcp"}}}).to_string()).unwrap();
        fs::write(
            plugin.join(".app.json"),
            json!({"apps":{"registered-fixture":{"id":"app-fixture"}}}).to_string(),
        )
        .unwrap();
        for name in ["owned-one", "owned-two"] {
            let path = plugin.join("skills").join(name);
            fs::create_dir_all(path.join("agents")).unwrap();
            fs::write(path.join("SKILL.md"),format!("---\nname: {name}\ndescription: Agent routing description\n---\n# Workflow {name}\n")).unwrap();
            fs::write(path.join("agents/openai.yaml"),format!("interface:\n  display_name: '{name} friendly'\n  short_description: 'A useful workflow'\n")).unwrap();
        }
        let data = root.join("data");
        let manager = Arc::new(AgentManager::new(&data).unwrap());
        let source = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Portable source".into(),
                kind: "plugins".into(),
                location: repo.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let full = detail(&manager, &source.id, "portable").unwrap();
        assert_eq!(full.name, "Portable identity");
        assert_eq!(full.version, "2.0.0");
        assert_eq!(full.review["metadata"]["developerName"], "Fixture team");
        assert!(
            full.review["metadata"].get("privacyPolicyURL").is_none(),
            "inline overlay replaces, rather than merges, compatibility overlay"
        );
        assert_eq!(full.review["bundledConnections"][0]["name"], "actual");
        assert_eq!(
            full.review["bundledSkills"][0]["displayName"],
            "owned-one friendly"
        );
        assert_eq!(full.review["registeredApps"][0]["id"], "registered-fixture");
        assert_eq!(full.review["registeredApps"][0]["available"], false);
        let installed_result = install(
            manager.clone(),
            &source.id,
            "portable",
            &full.revision,
            &mut cancel,
        )
        .await
        .unwrap();
        let connection = installed_result["integrationIds"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let owner_marker =
            fs::read(data.join("agent/skills/owned-one/.hstudio-origin.json")).unwrap();
        let first_id = skill_id(&data, "owned-one").unwrap();
        let second_id = skill_id(&data, "owned-two").unwrap();
        set_enabled(&manager, &source.id, "portable", false).unwrap();
        crate::integration_skills::delete(&manager, &first_id).unwrap();
        let independent = root.join("independent");
        fs::create_dir_all(&independent).unwrap();
        fs::write(independent.join("SKILL.md"),"---\nname: owned-one\ndescription: Independent replacement\n---\nPreserve this package.\n").unwrap();
        fs::write(independent.join(".hstudio-origin.json"), owner_marker).unwrap();
        crate::integration_skills::import(&data, &independent).unwrap();
        assert!(
            !data
                .join("agent/skills/owned-one/.hstudio-origin.json")
                .exists(),
            "manual import never replays ownership markers"
        );
        remove(&data, &source.id).unwrap();
        let installed = installed_entries(&manager).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].name, "Portable identity");
        assert_eq!(installed[0].installed_skill_ids, vec![second_id.clone()]);
        assert!(installed[0].review.get("content").is_none());
        assert_eq!(installed[0].review["hasContent"], true);
        let details = detail(&manager, &source.id, "portable").unwrap();
        assert_eq!(details.review["connections"][0]["id"], connection);
        let removed = uninstall(manager.clone(), &source.id, "portable")
            .await
            .unwrap();
        assert_eq!(removed["removedIntegrationIds"], json!([connection]));
        assert_eq!(removed["removedSkillIds"], json!([second_id]));
        assert_eq!(removed["preservedSkillIds"], json!([first_id]));
        assert!(!data.join("agent/skills/owned-two").exists());
        assert!(data.join("agent/skills/owned-one/SKILL.md").is_file());
        assert!(installed_entries(&manager).unwrap().is_empty());
        assert!(manager.integrations.get(&connection).is_err());
        assert!(!crate::integration_skills::disabled_ids(&data)
            .unwrap()
            .contains(&second_id));
        assert!(fs::read_dir(data.join("marketplaces/packages"))
            .unwrap()
            .next()
            .is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn standard_local_marketplace_resolves_from_repository_root_and_detects_portable_features(
    ) {
        let root = fixture();
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".agents/plugins")).unwrap();
        fs::create_dir_all(repo.join("plugins/portable/.codex-plugin")).unwrap();
        fs::create_dir_all(repo.join("plugins/portable/skills/sample")).unwrap();
        fs::write(repo.join(".agents/plugins/marketplace.json"),json!({"name":"fixture","plugins":[{"name":"portable","source":{"source":"local","path":"./plugins/portable"}}]}).to_string()).unwrap();
        fs::write(repo.join("plugins/portable/.codex-plugin/plugin.json"),json!({"name":"portable","description":"Portable fixture","version":"1.0.0","skills":"./skills","mcpServers":"./.mcp.json","license":"MIT"}).to_string()).unwrap();
        fs::write(
            repo.join("plugins/portable/.mcp.json"),
            json!({"mcpServers":{"fixture":{"type":"http","url":"https://example.com/mcp"}}})
                .to_string(),
        )
        .unwrap();
        fs::write(
            repo.join("plugins/portable/skills/sample/SKILL.md"),
            "---\nname: sample\ndescription: Sample workflow\n---\nSample\n",
        )
        .unwrap();
        let data = root.join("data");
        let source = save(
            &data,
            MarketplaceInput {
                id: None,
                name: "Standard".into(),
                kind: "plugins".into(),
                location: repo.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let entry = selected(
            &data,
            &source.id,
            "portable",
            &read(&data)
                .unwrap()
                .sources
                .into_iter()
                .find(|s| s.public.id == source.id)
                .unwrap()
                .entries[0]
                .public
                .revision,
        )
        .unwrap();
        assert!(entry.public.compatible);
        assert_eq!(
            entry.public.review["skills"][0],
            "plugins/portable/skills/sample"
        );
        let package = materialize(&data, &entry, &mut cancel)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            package_skill_paths(&entry, &package).unwrap(),
            vec![package.join("skills/sample")]
        );
        let input = integration_input(
            &entry,
            "fixture",
            &entry.package["mcpServers"]["fixture"],
            Some(&package),
        )
        .unwrap();
        assert_eq!(input.url, "https://example.com/mcp");
        assert!(input.catalog_id.unwrap().starts_with("marketplace:"));
        let manager = Arc::new(AgentManager::new(&data).unwrap());
        let installed_item = install(
            manager.clone(),
            &source.id,
            "portable",
            &entry.public.revision,
            &mut cancel,
        )
        .await
        .unwrap();
        let id = installed_item["integrationIds"][0].as_str().unwrap();
        manager.integrations.save_credentials(crate::integrations::IntegrationCredentialsInput {
            id: id.to_owned(), secret: Some("private-fixture-bearer".into()), env: None, headers: None,
        }).unwrap();
        set_enabled(&manager, &source.id, "portable", false).unwrap();
        let disabled = detail(&manager, &source.id, "portable").unwrap();
        assert!(disabled.installed);
        assert_eq!(disabled.enabled, Some(false));
        assert!(!manager.integrations.get(id).unwrap().enabled);
        assert!(manager.integrations.get(id).unwrap().has_secret);
        assert!(data.join("agent/skills/sample/SKILL.md").is_file());
        assert!(!manager
            .skills_for_session(&crate::agent::AgentSession::draft())
            .iter()
            .any(|skill| skill.name == "sample"));
        set_enabled(&manager, &source.id, "portable", true).unwrap();
        assert_eq!(
            detail(&manager, &source.id, "portable").unwrap().enabled,
            Some(true)
        );
        assert!(manager.integrations.get(id).unwrap().has_secret);
        assert!(manager
            .skills_for_session(&crate::agent::AgentSession::draft())
            .iter()
            .any(|skill| skill.name == "sample"));
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn stale_presentation_cache_refreshes_once_and_markdown_only_leaves_through_detail() {
        let root = fixture();
        let (data, source) = own_source(
            &root,
            "plugins",
            json!([{"id":"portable","name":"Old name","mcpServers":{"fixture":{"type":"http","url":"https://example.com/mcp"}}}]),
        );
        let (_tx, mut cancel) = watch::channel(false);
        refresh(&data, &source.id, &mut cancel).await.unwrap();
        let mut store = read(&data).unwrap();
        store
            .sources
            .iter_mut()
            .find(|s| s.public.id == source.id)
            .unwrap()
            .presentation_schema = 0;
        write(&data, &store).unwrap();
        fs::write(root.join("source/marketplace.json"),json!({"schemaVersion":1,"entries":[{"id":"portable","name":"Fresh name","mcpServers":{"fixture":{"type":"http","url":"https://example.com/mcp"}}}]}).to_string()).unwrap();
        let page = entries(&data, "plugins", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        assert_eq!(page["entries"][0]["name"], "Fresh name");
        let mut store = read(&data).unwrap();
        let saved = store
            .sources
            .iter_mut()
            .find(|s| s.public.id == source.id)
            .unwrap();
        assert_eq!(saved.presentation_schema, PRESENTATION_SCHEMA);
        saved.entries[0].public.review["content"] =
            json!("# Detailed instructions\n\nRead only when opened.");
        saved.entries[0].public.review["readme"] = json!("# README");
        write(&data, &store).unwrap();
        let page = entries(&data, "plugins", "", Some(&source.id), None, &mut cancel)
            .await
            .unwrap();
        let summary = &page["entries"][0];
        assert!(summary["review"].get("content").is_none());
        assert!(summary["review"].get("readme").is_none());
        assert_eq!(summary["review"]["hasContent"], true);
        let manager = AgentManager::new(&data).unwrap();
        let full = detail(&manager, &source.id, "portable").unwrap();
        assert!(full.review["content"]
            .as_str()
            .unwrap()
            .contains("Detailed instructions"));
        fs::write(
            root.join("source/marketplace.json"),
            json!({"schemaVersion":1,"entries":[]}).to_string(),
        )
        .unwrap();
        assert_eq!(
            entries(&data, "plugins", "", Some(&source.id), None, &mut cancel)
                .await
                .unwrap()["entries"]
                .as_array()
                .unwrap()
                .len(),
            1,
            "Ordinary list polling must not refresh a current cache"
        );
        fs::remove_dir_all(root).unwrap();
    }
    fn zip_fixture(path: &str, body: &[u8], mode: u32) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file(
                path,
                zip::write::SimpleFileOptions::default().unix_permissions(mode),
            )
            .unwrap();
        writer.write_all(body).unwrap();
        writer.finish().unwrap().into_inner()
    }
    #[test]
    fn archive_extraction_rejects_traversal_and_expansion_limits() {
        let root = fixture();
        let traversal = zip_fixture("../outside", b"private", 0o600);
        assert!(unpack(&traversal, &root, &json!({"type":"archive"})).is_err());
        assert!(!root.parent().unwrap().join("outside").exists());
        let oversize = zip_fixture("too-large", &vec![0; 8 * 1024 * 1024 + 1], 0o600);
        assert!(unpack(&oversize, &root, &json!({"type":"archive"})).is_err());
        let good = zip_fixture("repo-revision/plugins/sample/SKILL.md", b"fixture", 0o600);
        unpack(
            &good,
            &root,
            &json!({"type":"github","path":"plugins/sample"}),
        )
        .unwrap();
        assert_eq!(fs::read(root.join("SKILL.md")).unwrap(), b"fixture");
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn local_sources_do_not_copy_outside_symlink_targets() {
        let root = fixture();
        let (data, source) = skill_repo(&root);
        fs::write(root.join("outside"), "secret").unwrap();
        std::os::unix::fs::symlink(
            root.join("outside"),
            root.join("source/packages/fixture-skill/linked"),
        )
        .unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        assert!(refresh(&data, &source.id, &mut cancel).await.is_err());
        assert!(!data.join("agent/skills/fixture-skill").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn hosted_only_plugins_are_not_mistaken_for_portable_mcp_servers() {
        let source = defaults().remove(2).public;
        let mut entry = new_entry(&source, "hosted", "Hosted", "");
        entry.setup_notes = "Requires a hosted app connection".into();
        let cached = finish(entry, json!({})).unwrap();
        assert!(!cached.public.compatible);
        assert!(
            validate_mcp(&json!({"bad":{"type":"sse","url":"https://example.com/mcp"}})).is_err()
        );
        assert!(validate_mcp(
            &json!({"bad":{"command":"node","env":{"SERVICE_TOKEN":"inline-private-token"}}})
        )
        .is_err());
        assert!(raster(b"<svg onload='alert(1)'/>", "icon.svg").is_none());
    }
    #[test]
    fn nonportable_placeholders_are_identified_before_installing_and_declared_credentials_are_retained() {
        for server in [
            json!({"command":"node","env":{"API_KEY":"${API_KEY}"}}),
            json!({"command":"node","args":["${USER_SCRIPT}"]}),
            json!({"url":"https://example.com/mcp","headers":{"Authorization":"Bearer ${TOKEN}"}}),
        ] {
            let error = validate_mcp(&json!({"fixture":server})).unwrap_err();
            assert!(error.contains("configured manually"));
        }
        assert!(validate_mcp(&json!({"fixture":{"command":"node","args":["${PLUGIN_ROOT}/server.mjs"],"env":{"API_KEY":""}}})).is_ok());
        assert!(resolved_text("${API_KEY}", None).is_err());
        let source = defaults().remove(2).public;
        let entry = finish(new_entry(&source,"fixture","Fixture",""),json!({})).unwrap();
        let input = integration_input(&entry,"fixture",&json!({"command":"npx","args":["--yes","fixture@1.0.0"],"requiredEnvironment":["API_KEY"]}),None).unwrap();
        assert_eq!(input.env.unwrap()["API_KEY"], "");
        let input = integration_input(&entry,"fixture",&json!({"url":"https://example.com/mcp","requiredHeaders":["X-API-Key"]}),None,
        ).unwrap();
        assert_eq!(input.headers.unwrap()["X-API-Key"], "");
    }
    #[test]
    fn plugin_root_working_directories_resolve_without_escaping_the_installed_package() {
        let root = std::env::temp_dir().join(format!("hstudio-package-cwd-{}", uuid::Uuid::new_v4()));
        let package = root.join("package");
        fs::create_dir_all(package.join("scripts/nested")).unwrap();
        let source = defaults().remove(2).public;
        let entry = finish(new_entry(&source,"fixture","Fixture",""),json!({})).unwrap();
        for (cwd, expected) in [("${PLUGIN_ROOT}", package.clone()), ("${CODEX_PLUGIN_ROOT}/scripts/nested", package.join("scripts/nested"),
            ), ("./scripts/nested", package.join("scripts/nested")),
        ] {
            let input = integration_input(&entry,"fixture",&json!({"command":"node","cwd":cwd}),Some(&package),
            ).unwrap();
            assert_eq!(PathBuf::from(input.cwd.unwrap()), expected.canonicalize().unwrap());
        }
        for cwd in ["${PLUGIN_ROOT}/../outside", "../outside"] {
            assert!(integration_input(&entry,"fixture",&json!({"command":"node","cwd":cwd}),Some(&package)).is_err());
        }
        assert!(integration_input(&entry,"fixture",&json!({"command":"node","cwd":root.to_string_lossy()}),Some(&package)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn package_root_substitution_uses_windows_separators_without_rewriting_unrelated_text() {
        for root in [r"\\?\C:\Users\Test User\plugin", r"\\?\UNC\server\share\plugin",
        ] {
            assert_eq!(substitute_package_roots("${PLUGIN_ROOT}/scripts/server.mjs", root, true), format!(r"{root}\scripts\server.mjs"));
            assert_eq!(substitute_package_roots("--file=${CODEX_PLUGIN_ROOT}/scripts/a file.mjs", root, true), format!(r"--file={root}\scripts\a file.mjs"));
            assert_eq!(substitute_package_roots("--map=${PLUGIN_ROOT}/config.json=https://example.com/a/b", root, true), format!(r"--map={root}\config.json=https://example.com/a/b"));
            assert_eq!(substitute_package_roots("${PLUGIN_ROOT}/a;${CLAUDE_PLUGIN_ROOT}/b", root, true), format!(r"{root}\a;{root}\b"));
            for text in ["https://example.com/a/b", "--url=https://example.com/a/b", "plain/value",
            ] {
                assert_eq!(substitute_package_roots(text, root, true), text);
            }
        }
        assert_eq!(substitute_package_roots("${PLUGIN_ROOT}/scripts/a file.mjs", "/tmp/plugin", false), "/tmp/plugin/scripts/a file.mjs");
        // A literal marker in the filesystem path is not expanded recursively.
        assert_eq!(substitute_package_roots("${PLUGIN_ROOT}/server.mjs", r"\\?\C:\${PLUGIN_ROOT}", true), r"\\?\C:\${PLUGIN_ROOT}\server.mjs");
    }
    #[cfg(windows)]
    #[test]
    fn windows_canonical_package_paths_work_for_commands_arguments_and_working_directories() {
        let root = std::env::temp_dir().join(format!("hstudio-verbatim-package-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("scripts/nested")).unwrap();
        fs::write(root.join("scripts/nested/server.mjs"), "// fixture").unwrap();
        let package = root.canonicalize().unwrap();
        assert!(package.to_string_lossy().starts_with(r"\\?\"));
        let source = defaults().remove(2).public;
        let entry = finish(new_entry(&source,"fixture","Fixture",""),json!({})).unwrap();
        let input = integration_input(&entry,"fixture",&json!({"command":"${PLUGIN_ROOT}/scripts/nested/server.mjs","args":["${CODEX_PLUGIN_ROOT}/scripts/nested/server.mjs","https://example.com/a/b"],"cwd":"${CLAUDE_PLUGIN_ROOT}/scripts/nested"}),Some(&package)).unwrap();
        assert!(Path::new(&input.command).is_file());
        assert!(Path::new(&input.args[0]).is_file());
        assert!(Path::new(input.cwd.as_ref().unwrap()).is_dir());
        assert_eq!(input.args[1], "https://example.com/a/b");
        assert_eq!(Path::new(input.cwd.as_ref().unwrap()).canonicalize().unwrap(), package.join("scripts").join("nested"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn immutable_github_packages_select_only_their_files_and_preserve_source_notices() {
        let git = GitSnapshot {
            raw_client: Arc::new(tokio::sync::OnceCell::new()),
            github: Github {
                repo: "example/catalog".into(),
                reference: "main".into(),
                path: String::new(),
            },
            commit: "a".repeat(40),
            files: Arc::new(vec![
                "LICENSE".into(),
                "plugins/selected/SKILL.md".into(),
                "plugins/selected/scripts/run.sh".into(),
                "plugins/other/large.bin".into(),
            ]),
            executables: Arc::new(HashSet::from(["plugins/selected/scripts/run.sh".into()])),
            links: Arc::new(vec![]),
        };
        let package = git.package("plugins/selected");
        let files = package["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert!(files
            .iter()
            .all(|record| !record["path"].as_str().unwrap().contains("/other/")));
        assert!(files
            .iter()
            .any(|record| record["relativePath"] == ".hstudio-source-notices/LICENSE"));
        assert!(files.iter().any(
            |record| record["relativePath"] == "scripts/run.sh" && record["executable"] == true
        ));
        assert!(page_offset(Some(&usize::MAX.to_string())).is_err());
    }
    #[test]
    fn missing_zero_or_noninteger_model_sizes_are_not_offered_as_downloadable() {
        let source = defaults().remove(0).public;
        for size in [Value::Null, json!(0), json!("4096")] {
            let manifest = json!({"schemaVersion":1,"entries":[{"id":"model","name":"Model","kind":"models","model":{"url":"https://example.com/model.gguf","sha256":"a".repeat(64),"fileName":"model.gguf","sizeBytes":size}}]});
            let entry = own_manifest(&source, &manifest, None).unwrap().remove(0);
            assert!(!entry.public.compatible);
            assert!(entry.public.setup_notes.contains("sizeBytes"));
        }
        let split=own_manifest(&source,&json!({"schemaVersion":1,"entries":[{"id":"split","name":"Split","kind":"models","model":{"url":"https://example.com/model.gguf","sha256":"a".repeat(64),"fileName":"model-00001-of-00002.gguf","sizeBytes":4096}}]}),None).unwrap().remove(0);
        assert!(!split.public.compatible);
        assert!(split.public.setup_notes.contains("Split GGUF"));
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Reads live GitHub catalogs into an isolated directory; installs nothing"]
    async fn public_plugin_catalog_refresh_has_no_cached_network_failures() {
        let root = std::env::temp_dir().join(format!("hstudio-live-catalog-{}", uuid::Uuid::new_v4()));
        let (_tx, mut cancel) = watch::channel(false);
        for id in ["openai-plugins", "openai-community"] {
            let started = std::time::Instant::now();
            let source = refresh(&root, id, &mut cancel).await.unwrap();
            let saved = read(&root).unwrap().sources.into_iter().find(|source| source.public.id == id).unwrap();
            assert!(source.entry_count > 0);
            assert_eq!(saved.presentation_schema, PRESENTATION_SCHEMA);
            for entry in saved.entries {
                assert!(plugin_catalog_result(&source, &entry.public.id, Err(entry.public.setup_notes)).is_ok());
            }
            eprintln!("{id}: {} entries, {:.2}s, no network errors cached as plugins", source.entry_count, started.elapsed().as_secs_f64());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    #[ignore = "Downloads public Apache-2.0 skill/plugin packages into an isolated fixture; no scripts or MCP processes run"]
    async fn public_openai_catalogs_refresh_and_install_real_portable_packages() {
        let root = std::env::temp_dir().join(format!(
            "hstudio-live-marketplaces-{}",
            uuid::Uuid::new_v4()
        ));
        let manager = Arc::new(AgentManager::new(&root).unwrap());
        let (_tx, mut cancel) = watch::channel(false);
        let skills = refresh(&root, "openai-skills", &mut cancel).await.unwrap();
        assert!(skills.entry_count > 10);
        let page = entries(
            &root,
            "skills",
            "gh-address-comments",
            Some("openai-skills"),
            None,
            &mut cancel,
        )
        .await
        .unwrap();
        let entry = page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "gh-address-comments")
            .unwrap();
        let result_ = install_skill(
            &root,
            "openai-skills",
            "gh-address-comments",
            entry["revision"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        assert_eq!(result_["skillIds"].as_array().unwrap().len(), 1);
        assert!(
            fs::read_to_string(root.join("agent/skills/gh-address-comments/LICENSE.txt"))
                .unwrap()
                .contains("Apache")
        );
        let plugins = refresh(&root, "openai-community", &mut cancel)
            .await
            .unwrap();
        assert!(plugins.entry_count >= 4);
        let page = entries(
            &root,
            "plugins",
            "react-native-to-swiftui",
            Some("openai-community"),
            None,
            &mut cancel,
        )
        .await
        .unwrap();
        let entry = page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "react-native-to-swiftui")
            .unwrap();
        assert_eq!(entry["compatible"], true);
        let result_ = install(
            manager.clone(),
            "openai-community",
            "react-native-to-swiftui",
            entry["revision"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        assert!(!result_["skillIds"].as_array().unwrap().is_empty());
        assert!(manager.integrations.list().unwrap().is_empty());
        let receipts = read(&root).unwrap().receipts;
        let package = PathBuf::from(
            receipts
                .iter()
                .find(|r| r.entry_id == "react-native-to-swiftui")
                .unwrap()
                .package_path
                .as_ref()
                .unwrap(),
        );
        assert!(package.join("LICENSE").is_file());
        assert!(package.join(".hstudio-source-notices/LICENSE").is_file());
        let public_plugins = refresh(&root, "openai-plugins", &mut cancel).await.unwrap();
        assert!(public_plugins.entry_count > 20);
        let page = entries(
            &root,
            "plugins",
            "linear",
            Some("openai-plugins"),
            None,
            &mut cancel,
        )
        .await
        .unwrap();
        let linear = page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "linear")
            .unwrap();
        assert_eq!(linear["compatible"], true);
        let installed_linear = install(
            manager.clone(),
            "openai-plugins",
            "linear",
            linear["revision"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        assert_eq!(
            installed_linear["integrationIds"].as_array().unwrap().len(),
            1
        );
        let configured = manager.integrations.list().unwrap();
        assert_eq!(configured.len(), 1);
        assert_eq!(configured[0].url, "https://mcp.linear.app/mcp");
        assert_eq!(configured[0].status, "notConnected");
        drop(manager);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod cloudflare_live_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Fetches the public MIT Cloudflare package into disposable private storage; no MCP connection, OAuth or scripts execute"]
    async fn cloudflare_reference_library_installs_with_metadata_and_real_group_enable_state() {
        let root =
            std::env::temp_dir().join(format!("hstudio-cloudflare-live-{}", uuid::Uuid::new_v4()));
        let manager = Arc::new(AgentManager::new(&root).unwrap());
        let (_tx, mut cancel) = watch::channel(false);
        let mut store = read(&root).unwrap();
        let source = store
            .sources
            .iter()
            .find(|source| source.public.id == "openai-plugins")
            .unwrap()
            .public
            .clone();
        let github = Github::parse(&source.location).unwrap().unwrap();
        let files = Files::Git(GitSnapshot::load(github, &mut cancel).await.unwrap());
        let cloudflare = plugin_entry(
            &source,
            &files,
            "cloudflare",
            "plugins/cloudflare",
            cancel.clone(),
        )
        .await
        .unwrap();
        let saved = store
            .sources
            .iter_mut()
            .find(|saved| saved.public.id == source.id)
            .unwrap();
        saved.entries = vec![cloudflare];
        saved.presentation_schema = PRESENTATION_SCHEMA;
        saved.public.last_refreshed = Some(chrono::Utc::now().to_rfc3339());
        saved.public.entry_count = 1;
        saved.public.status = "ready".into();
        write(&root, &store).unwrap();
        let page = entries(
            &root,
            "plugins",
            "cloudflare",
            Some("openai-plugins"),
            None,
            &mut cancel,
        )
        .await
        .unwrap();
        let entry = page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "cloudflare")
            .unwrap();
        assert_eq!(entry["compatible"], true);
        let preview = detail(&manager, "openai-plugins", "cloudflare").unwrap();
        assert!(preview.review["content"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
        let started = std::time::Instant::now();
        let result = install(
            manager.clone(),
            "openai-plugins",
            "cloudflare",
            entry["revision"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(150));
        assert!(result["skillIds"].as_array().unwrap().len() >= 9);
        assert_eq!(result["integrationIds"].as_array().unwrap().len(), 1);
        let skills = crate::integration_skills::list(&manager).unwrap();
        let skill = skills
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["name"] == "cloudflare")
            .unwrap();
        assert_eq!(skill["displayName"], "Cloudflare");
        assert!(skill["shortDescription"]
            .as_str()
            .unwrap()
            .contains("Cloudflare product"));
        assert!(skill["description"]
            .as_str()
            .unwrap()
            .starts_with("Comprehensive Cloudflare"));
        assert!(skill["icon"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        let details =
            crate::integration_skills::detail(&manager, skill["id"].as_str().unwrap()).unwrap();
        assert!(details["content"]
            .as_str()
            .unwrap()
            .contains("Cloudflare Platform Skill"));
        assert!(details["files"].as_array().unwrap().len() > 256);
        set_enabled(&manager, "openai-plugins", "cloudflare", false).unwrap();
        assert_eq!(
            detail(&manager, "openai-plugins", "cloudflare")
                .unwrap()
                .enabled,
            Some(false)
        );
        assert!(root.join("agent/skills/cloudflare/SKILL.md").exists());
        assert!(!manager
            .skills_for_session(&crate::agent::AgentSession::draft())
            .iter()
            .any(|skill| skill.name == "cloudflare"));
        set_enabled(&manager, "openai-plugins", "cloudflare", true).unwrap();
        assert_eq!(
            detail(&manager, "openai-plugins", "cloudflare")
                .unwrap()
                .enabled,
            Some(true)
        );
        assert!(manager
            .skills_for_session(&crate::agent::AgentSession::draft())
            .iter()
            .any(|skill| skill.name == "cloudflare"));
        assert!(manager
            .integrations
            .list()
            .unwrap()
            .iter()
            .all(|integration| integration.status == "notConnected"));
        let source = store
            .sources
            .iter()
            .find(|source| source.public.id == "openai-skills")
            .unwrap()
            .public
            .clone();
        let github = Github::parse(&source.location).unwrap().unwrap();
        let files = Files::Git(GitSnapshot::load(github, &mut cancel).await.unwrap());
        let figma = skill_entry(
            &source,
            &files,
            "skills/.curated/figma",
            "figma",
            &mut cancel,
        )
        .await
        .unwrap();
        assert_eq!(figma.public.name, "Figma");
        assert_eq!(
            figma.public.description,
            "Use Figma MCP for design-to-code work"
        );
        assert!(figma
            .public
            .icon
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(figma.public.review["content"]
            .as_str()
            .unwrap()
            .contains("Figma"));
        drop(manager);
        fs::remove_dir_all(root).unwrap();
    }
}
