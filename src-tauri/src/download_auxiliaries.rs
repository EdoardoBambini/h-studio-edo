//! Resolve optional components from the same immutable catalog revision.
//! The selected files enter the ordinary verified download queue independently.
use super::*;
use crate::gguf::{self, Metadata, ModelRole};
use crate::library::LocalModel;
use std::{cmp::Reverse, collections::HashSet};

const EMBEDDED_MTP: &str = "embedded-mtp";
const MAX_CANDIDATES: usize = 12;

/// Read only the durable pairing decisions. The headless provider must not
/// restore, pause, rewrite or quarantine the desktop's download journal.
pub(crate) fn saved_profile_source(data_dir: &Path) -> Result<Downloads, String> {
    #[derive(Deserialize)]
    struct Pairings {
        version: u32,
        #[serde(default)]
        auxiliary_selections: Vec<Selection>,
    }
    let path = data_dir.join("downloads.json");
    let source = Downloads::default();
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(source),
        Err(error) => return Err(format!("Cannot read auxiliary pairings: {error}")),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_JOURNAL_BYTES {
        return Err("Saved auxiliary pairings are unavailable; automatic pairing was skipped".into());
    }
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(&path).map_err(|error| error.to_string())?;
    if !file.metadata().map_err(|error| error.to_string())?.is_file() {
        return Err("Saved auxiliary pairings are unavailable".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_JOURNAL_BYTES + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES { return Err("Saved auxiliary pairings exceed their size limit".into()); }
    let saved: Pairings = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if saved.version != 1 || saved.auxiliary_selections.len() > MAX_JOBS {
        return Err("Saved auxiliary pairings have an unsupported format".into());
    }
    *source.auxiliary_selections.lock().map_err(lock_err)? = saved.auxiliary_selections.into_iter().filter(Selection::valid).collect();
    Ok(source)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Choice {
    id: String,
    name: String,
    kind: String,
    size_bytes: u64,
    local_path: Option<String>,
    embedded: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asset {
    file: String,
    sha256: String,
    size_bytes: u64,
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<groups::Part>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    verified: Vec<FileFingerprint>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Selection {
    repo: String,
    revision: String,
    primary: Asset,
    vision: Option<Asset>,
    acceleration: Option<(String, Option<Asset>)>,
    vision_enabled: bool,
    acceleration_enabled: bool,
}

impl Selection {
    pub(super) fn valid(&self) -> bool {
        validate_repo(&self.repo).is_ok()
            && hex(&self.revision, 40)
            && self.primary.valid()
            && self.vision.as_ref().is_none_or(Asset::valid)
            && self.acceleration.as_ref().is_none_or(|(kind, file)| {
                matches!(
                    kind.as_str(),
                    "draft-mtp" | "draft-dflash" | "draft-eagle3" | "draft-dspark"
                ) && file.as_ref().map_or(kind == "draft-mtp", Asset::valid)
            })
    }
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Asset {
    fn from_row(
        row: &Value,
        directory: &Path,
        repo: &str,
        models: &[LocalModel],
    ) -> Result<Self, String> {
        let file = row["name"].as_str().ok_or("Catalog filename is missing")?;
        validate_file(file)?;
        if let Some(reason) = row["unsupportedReason"].as_str() {
            return Err(reason.into());
        }
        let size_bytes = row["sizeBytes"]
            .as_u64()
            .filter(|size| *size > 0)
            .ok_or("A published file size is required")?;
        let sha256 = row["sha256"]
            .as_str()
            .filter(|sha| hex(sha, 64))
            .ok_or("A published SHA-256 is required")?
            .to_ascii_lowercase();
        let parts: Vec<groups::Part> = if row["splitFiles"].is_array() {
            serde_json::from_value(row["splitFiles"].clone())
                .map_err(|_| "Invalid split model manifest")?
        } else {
            Vec::new()
        };
        let path = directory.join(repo.replace('/', "--")).join(file);
        let (local, path) = if let Some(first) = parts.first() {
            (
                groups::annotate(row, models, directory, repo),
                path.with_file_name(format!("split-{sha256}"))
                    .join(groups::basename(first)?),
            )
        } else {
            (
                crate::library::local_download_match(
                    models, directory, repo, file, size_bytes, &sha256,
                ),
                path,
            )
        };
        let path = match local {
            Some((_, "destination-conflict")) => {
                return Err(
                    "An existing file conflicts with this download. It was kept unchanged.".into(),
                )
            }
            Some((path, _)) => PathBuf::from(path)
                .canonicalize()
                .map_err(|e| e.to_string())?,
            None => path,
        };
        Ok(Self {
            file: file.into(),
            sha256,
            size_bytes,
            path,
            parts,
            verified: Vec::new(),
        })
    }

    fn valid(&self) -> bool {
        self.path.is_absolute()
            && self.path.as_os_str().len() <= 4096
            && validate_file(&self.file).is_ok()
            && hex(&self.sha256, 64)
            && self.size_bytes > 0
            && self.parts.len() <= 1024
            && self.parts.iter().all(|part| {
                validate_file(&part.file).is_ok() && hex(&part.sha256, 64) && part.size_bytes > 0
            })
    }

    fn members(&self) -> Vec<(PathBuf, u64, &str)> {
        if self.parts.is_empty() {
            vec![(self.path.clone(), self.size_bytes, &self.sha256)]
        } else {
            self.parts
                .iter()
                .filter_map(|part| {
                    Some((
                        self.path.with_file_name(groups::basename(part).ok()?),
                        part.size_bytes,
                        part.sha256.as_str(),
                    ))
                })
                .collect()
        }
    }

    fn fingerprints(&self) -> Option<Vec<FileFingerprint>> {
        let members = self.members();
        if members.len() != self.parts.len().max(1) {
            return None;
        }
        members
            .iter()
            .map(|(path, size, _)| groups::safe_fingerprint(path).filter(|fp| fp.size == *size))
            .collect()
    }

    fn ready(&self, downloads: &Downloads) -> bool {
        let Some(fingerprints) = self.fingerprints() else {
            return false;
        };
        if self.verified == fingerprints
            || read_receipt(&self.path).is_some_and(|receipt| {
                receipt["sha256"] == self.sha256
                    && receipt["sizeBytes"] == self.size_bytes
                    && verified_receipt(&receipt, &fingerprints)
            })
        {
            return true;
        }
        let Ok(jobs) = downloads.jobs.lock() else {
            return false;
        };
        jobs.values().any(|job| {
            if job.status != "completed" || !self.matches_job(job) {
                return false;
            }
            if self.parts.is_empty() {
                downloads
                    .verified_files
                    .lock()
                    .ok()
                    .and_then(|files| files.get(&job.id).cloned())
                    .as_ref()
                    == fingerprints.first()
            } else {
                downloads
                    .groups
                    .lock()
                    .ok()
                    .and_then(|groups| groups.get(&job.id).map(|group| group.completed(job)))
                    .unwrap_or(false)
            }
        })
    }

    fn matches_job(&self, job: &DownloadJob) -> bool {
        self.sha256 == job.sha256
            && self.size_bytes == job.total_bytes
            && Path::new(&job.destination)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&job.destination))
                == self.path
    }

    fn choice(&self, kind: &str) -> Choice {
        Choice {
            id: self.file.clone(),
            name: self.file.rsplit('/').next().unwrap_or(&self.file).into(),
            kind: kind.into(),
            size_bytes: self.size_bytes,
            local_path: self
                .fingerprints()
                .map(|_| self.path.to_string_lossy().into()),
            embedded: false,
        }
    }
}

fn read_receipt(path: &Path) -> Option<Value> {
    use std::io::Read;
    let handle = groups::read_regular(&path.with_extension("gguf.source.json")).ok()?;
    let mut bytes = Vec::new();
    handle.take(16 * 1024 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 16 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn verified_receipt(receipt: &Value, fingerprints: &[FileFingerprint]) -> bool {
    if let [file] = fingerprints {
        serde_json::to_value(file).is_ok_and(|actual| receipt.get("verifiedFile") == Some(&actual))
    } else {
        receipt["verifiedPartsDigest"]
            .as_str()
            .zip(fingerprint_digest(&fingerprints).as_deref())
            .is_some_and(|(stored, actual)| stored == actual)
    }
}

fn embedded_choice() -> Choice {
    Choice {
        id: EMBEDDED_MTP.into(),
        name: "Built-in MTP".into(),
        kind: "draft-mtp".into(),
        size_bytes: 0,
        local_path: None,
        embedded: true,
    }
}

fn normalized_file(path: &str) -> (&str, &str) {
    let (parent, basename) = path.rsplit_once('/').unwrap_or(("", path));
    (parent, basename.strip_suffix(".gguf").unwrap_or(basename))
}

fn sibling_depth(primary: &str, candidate: &str) -> Option<usize> {
    let (primary, _) = normalized_file(primary);
    let (candidate, _) = normalized_file(candidate);
    // Common packaging also keeps draft files in MTP/ or DFlash/ under
    // the primary directory. Strip those named folders before ranking.
    let candidate = candidate
        .split('/')
        .filter(|part| {
            !matches!(
                part.to_ascii_lowercase().as_str(),
                "" | "mtp"
                    | "dflash"
                    | "dflash2"
                    | "eagle3"
                    | "dspark"
                    | "draft"
                    | "drafts"
                    | "vision"
                    | "mmproj"
                    | "projector"
            )
        })
        .collect::<Vec<_>>();
    let primary = primary
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    (candidate.len() <= primary.len() && primary.starts_with(&candidate)).then_some(candidate.len())
}

fn quantization(stem: &str) -> (String, u8) {
    let stem = stem.to_ascii_lowercase();
    for suffix in stem.split(['-', '.']) {
        let first = suffix.split('_').next().unwrap_or("");
        let bits = match first {
            "f16" | "bf16" => Some(16),
            "f32" => Some(32),
            _ => first
                .strip_prefix("iq")
                .or_else(|| first.strip_prefix('q'))
                .and_then(|bits| bits.parse::<u8>().ok())
                .filter(|bits| (1..=8).contains(bits)),
        };
        if let Some(bits) = bits {
            return (suffix.into(), bits);
        }
    }
    (String::new(), 0)
}

fn family(path: &str) -> String {
    let stem = normalized_file(path).1.to_ascii_lowercase();
    let (quant, _) = quantization(&stem);
    let identity = if quant.is_empty() {
        stem.as_str()
    } else {
        stem.split(&quant).next().unwrap_or(&stem)
    };
    identity
        .split(['-', '.', '_'])
        .filter(|part| {
            !matches!(
                *part,
                "mmproj"
                    | "mtp"
                    | "dflash"
                    | "dflash2"
                    | "dspark"
                    | "eagle3"
                    | "projector"
                    | "draft"
                    | "model"
                    | "vision"
            )
        })
        .filter(|part| !part.is_empty())
        .collect()
}

fn same_family(left: &str, right: &str) -> bool {
    let left = family(left);
    let right = family(right);
    !left.is_empty()
        && !right.is_empty()
        && (left == right
            || left.len().min(right.len()) >= 8
                && (left.starts_with(&right) || right.starts_with(&left)))
}

fn candidate_kind(file: &str) -> Option<bool> {
    let name = file.to_ascii_lowercase();
    let tokens: Vec<_> = name.split(['-', '.', '_', '/']).collect();
    if tokens
        .iter()
        .any(|token| matches!(*token, "mmproj" | "projector"))
    {
        Some(true)
    } else if tokens.iter().any(|token| {
        matches!(
            *token,
            "mtp" | "dflash" | "dflash2" | "eagle3" | "dspark" | "draft" | "drafter"
        )
    }) {
        Some(false)
    } else {
        None
    }
}

type Rank = (bool, usize, bool, Reverse<u8>);
fn rank(primary: &str, other: &str) -> Option<Rank> {
    let depth = sibling_depth(primary, other)?;
    let same_family = same_family(primary, other);
    let (main_quant, main_bits) = quantization(normalized_file(primary).1);
    let (aux_quant, aux_bits) = quantization(normalized_file(other).1);
    Some((
        same_family,
        depth,
        !main_quant.is_empty() && main_quant == aux_quant,
        Reverse(if main_bits == 0 || aux_bits == 0 {
            u8::MAX
        } else {
            main_bits.abs_diff(aux_bits)
        }),
    ))
}

async fn inspect_asset(
    client: &Client,
    repo: &str,
    revision: &str,
    asset: &Asset,
) -> Result<Metadata, String> {
    let (name, total) = asset
        .parts
        .first()
        .map(|part| (part.file.as_str(), part.size_bytes))
        .unwrap_or((&asset.file, asset.size_bytes));
    let mut url = url::Url::parse("https://huggingface.co/").unwrap();
    url.path_segments_mut()
        .map_err(|_| "Invalid model URL")?
        .pop_if_empty()
        .extend(repo.split('/'))
        .push("resolve")
        .push(revision)
        .extend(name.split('/'));
    inspect_header_metadata(
        client,
        url,
        total,
        MAX_INSPECTION_BYTES,
        256 * 1024,
        Some(name),
        false,
    )
    .await
    .map(|(metadata, _)| metadata)
}

#[derive(Clone)]
struct Candidate {
    choice: Choice,
    asset: Option<Asset>,
    rank: Rank,
}

fn recommendation<'a>(
    candidates: &'a [Candidate],
    file: &str,
    vision: bool,
    one_family: bool,
    complete: bool,
) -> Option<&'a str> {
    if !vision && candidates.iter().any(|candidate| candidate.choice.embedded) {
        return Some(EMBEDDED_MTP);
    }
    if !complete {
        return None;
    }
    let first = candidates.first()?;
    if vision
        && !first.rank.0
        && (!one_family || (!family(&first.choice.id).is_empty() && !family(file).is_empty()))
    {
        return None;
    }
    if candidates.iter().skip(1).any(|candidate| {
        candidate.rank == first.rank || !vision && candidate.choice.kind != first.choice.kind
    }) {
        return None;
    }
    Some(&first.choice.id)
}

#[derive(Clone)]
struct Plan {
    catalog: Value,
    primary: Asset,
    vision: Vec<Candidate>,
    acceleration: Vec<Candidate>,
    one_family: bool,
    vision_complete: bool,
    acceleration_complete: bool,
}

pub(super) struct CachedPlan {
    repo: String,
    revision: String,
    file: String,
    plan: Plan,
}

fn catalog_row<'a>(catalog: &'a Value, file: &str) -> Result<&'a Value, String> {
    catalog["files"]
        .as_array()
        .and_then(|files| files.iter().find(|row| row["name"] == file))
        .ok_or("File was not found in that repository revision".into())
}

#[allow(clippy::too_many_arguments)]
async fn plan(
    client: &Client,
    directory: &Path,
    repo: &str,
    file: &str,
    revision: &str,
    models: &[LocalModel],
    inspect: bool,
) -> Result<Plan, String> {
    validate_repo(repo)?;
    validate_file(file)?;
    if !hex(revision, 40) {
        return Err("Model download requires an immutable repository revision".into());
    }
    let catalog = repository(client, repo, Some(revision)).await?;
    if catalog["revision"] != revision {
        return Err("The repository returned a different revision".into());
    }
    let row = catalog_row(&catalog, file)?;
    let primary = Asset::from_row(row, directory, repo, models)?;
    let mut result = Plan {
        catalog,
        primary,
        vision: Vec::new(),
        acceleration: Vec::new(),
        one_family: false,
        vision_complete: true,
        acceleration_complete: true,
    };
    if !inspect {
        return Ok(result);
    }
    let files = result.catalog["files"]
        .as_array()
        .ok_or("No repository files")?;
    let mut possible = files
        .iter()
        .filter_map(|row| {
            let name = row["name"].as_str()?;
            if name == file {
                return None;
            }
            Some((candidate_kind(name)?, rank(file, name)?, row))
        })
        .collect::<Vec<_>>();
    possible.sort_by_key(|(_, rank, _)| Reverse(*rank));
    let mut entries = Vec::new();
    for (vision, rank, row) in possible {
        if entries.len() >= MAX_CANDIDATES {
            if vision {
                result.vision_complete = false;
            } else {
                result.acceleration_complete = false;
            }
            continue;
        }
        if let Ok(asset) = Asset::from_row(row, directory, repo, models) {
            if vision && !asset.parts.is_empty() {
                continue;
            }
            entries.push((vision, rank, asset));
        }
    }
    let check_target = tokio::time::timeout(
        Duration::from_secs(18),
        inspect_asset(client, repo, revision, &result.primary),
    );
    let check_auxiliaries = futures_util::stream::iter(entries)
        .map(|(vision, rank, asset)| async move {
            let metadata = tokio::time::timeout(
                Duration::from_secs(12),
                inspect_asset(client, repo, revision, &asset),
            )
            .await
            .ok()
            .and_then(Result::ok);
            (vision, rank, asset, metadata)
        })
        .buffer_unordered(6)
        .collect::<Vec<_>>();
    let (target, checked) = tokio::join!(check_target, check_auxiliaries);
    let target = target.ok().and_then(Result::ok);
    if target.as_ref().is_some_and(|header| {
        header.role.is_auxiliary()
            || header.role == ModelRole::Embedding
            || header.compatibility_error.is_some()
    }) {
        return Ok(result);
    }
    if target
        .as_ref()
        .is_some_and(|metadata| metadata.capabilities.embedded_mtp == Some(true))
    {
        result.acceleration.push(Candidate {
            choice: embedded_choice(),
            asset: None,
            rank: (true, usize::MAX, true, Reverse(0)),
        });
    }
    for (vision, rank, asset, metadata) in checked {
        let Some(metadata) = metadata else {
            if vision {
                result.vision_complete = false;
            } else {
                result.acceleration_complete = false;
            }
            continue;
        };
        if metadata.compatibility_error.is_some() {
            continue;
        }
        if vision
            && metadata.role == ModelRole::Projector
            && metadata.capabilities.image_input == Some(true)
            && !metadata.split_count.is_some_and(|count| count > 1)
        {
            result.vision.push(Candidate {
                choice: asset.choice("vision"),
                asset: Some(asset),
                rank,
            });
        } else if !vision && metadata.role == ModelRole::Draft {
            if let (Some(target), Some(kind)) = (
                target.as_ref(),
                metadata.capabilities.draft_method.as_deref(),
            ) {
                if gguf::validate_draft_compatibility(target, &metadata, kind).is_ok() {
                    result.acceleration.push(Candidate {
                        choice: asset.choice(kind),
                        asset: Some(asset),
                        rank,
                    });
                }
            }
        }
    }
    for candidates in [&mut result.vision, &mut result.acceleration] {
        candidates.sort_by(|a, b| b.rank.cmp(&a.rank).then(a.choice.id.cmp(&b.choice.id)));
    }
    if let Some(projector) = result.vision.first() {
        // A generic mmproj can be conclusive in a subdirectory dedicated to
        // one model even when the repository also hosts other model families.
        let mut families = files
            .iter()
            .filter_map(|row| {
                let name = row["name"].as_str()?;
                (candidate_kind(name).is_none()
                    && row["unsupportedReason"].is_null()
                    && sibling_depth(name, &projector.choice.id).is_some())
                .then(|| family(name))
            })
            .collect::<HashSet<_>>();
        families.insert(family(file));
        result.one_family = families.len() <= 1;
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub async fn discover(
    downloads: &Downloads,
    client: &Client,
    directory: &Path,
    repo: &str,
    file: &str,
    revision: &str,
    models: &[LocalModel],
) -> Result<Value, String> {
    let plan = plan(client, directory, repo, file, revision, models, true).await?;
    let choices = |candidates: &[Candidate], vision, complete| {
        json!({"recommended":recommendation(candidates, file, vision, plan.one_family, complete),
            "candidates":candidates.iter().map(|candidate| &candidate.choice).collect::<Vec<_>>()})
    };
    let result = json!({"vision":choices(&plan.vision, true, plan.vision_complete),
        "acceleration":choices(&plan.acceleration, false, plan.acceleration_complete)});
    let mut cache = downloads.auxiliary_cache.lock().map_err(lock_err)?;
    cache.retain(|entry| !(entry.repo == repo && entry.revision == revision && entry.file == file));
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push(CachedPlan {
        repo: repo.into(),
        revision: revision.into(),
        file: file.into(),
        plan,
    });
    Ok(result)
}

async fn verify_on_disk(asset: &mut Asset, downloads: &Downloads) -> Result<bool, String> {
    if !asset.path.exists() {
        return Ok(false);
    }
    if asset.ready(downloads) {
        asset.verified = asset
            .fingerprints()
            .ok_or("A file changed while its checksum was verified")?;
        return Ok(true);
    }
    let before = asset
        .fingerprints()
        .ok_or("The existing file has changed or is incomplete. It was kept unchanged.")?;
    for (path, _, sha) in asset.members() {
        let mut file = tokio::fs::File::from_std(groups::read_regular(&path)?);
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 1024 * 1024];
        loop {
            if downloads.closing.load(Ordering::Acquire) {
                return Err("The app is closing".into());
            }
            let size = file.read(&mut buffer).await.map_err(|e| e.to_string())?;
            if size == 0 {
                break;
            }
            digest.update(&buffer[..size]);
        }
        if format!("{:x}", digest.finalize()) != sha {
            return Err(format!(
                "{} does not match the published SHA-256. The existing file was kept unchanged.",
                path.display()
            ));
        }
    }
    if asset.fingerprints().as_ref() != Some(&before) {
        return Err("A file changed while its checksum was verified".into());
    }
    asset.verified = before;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub async fn start_bundle(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
    vision: Option<String>,
    acceleration: Option<String>,
    models: Vec<LocalModel>,
) -> Result<(), String> {
    downloads.require_ready()?;
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|e| e.to_string())?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    let cached = downloads
        .auxiliary_cache
        .lock()
        .map_err(lock_err)?
        .iter()
        .find(|entry| entry.repo == repo && entry.revision == revision && entry.file == file)
        .map(|entry| entry.plan.clone());
    let mut plan = match cached {
        Some(plan) => plan,
        None => {
            plan(
                &client,
                &directory,
                &repo,
                &file,
                &revision,
                &models,
                vision.is_some() || acceleration.is_some(),
            )
            .await?
        }
    };
    let asset =
        |id: &str| Asset::from_row(catalog_row(&plan.catalog, id)?, &directory, &repo, &models);
    plan.primary = asset(&file)?;
    let mut vision_asset = match &vision {
        Some(id) => {
            if !plan
                .vision
                .iter()
                .any(|candidate| &candidate.choice.id == id)
            {
                return Err(
                    "This projector could not be verified for the selected repository revision"
                        .into(),
                );
            }
            Some(asset(id)?)
        }
        None => None,
    };
    let mut acceleration_asset = match &acceleration {
        Some(id) => {
            let candidate = plan
                .acceleration
                .iter()
                .find(|candidate| &candidate.choice.id == id)
                .ok_or("This draft could not be verified for the selected model")?;
            Some((
                candidate.choice.kind.clone(),
                candidate.asset.as_ref().map(|_| asset(id)).transpose()?,
            ))
        }
        None => None,
    };
    let _setup = downloads.auxiliary_gate.lock().await;
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing".into());
    }
    let mut missing = Vec::new();
    for asset in std::iter::once(&mut plan.primary)
        .chain(vision_asset.iter_mut())
        .chain(
            acceleration_asset
                .iter_mut()
                .filter_map(|(_, asset)| asset.as_mut()),
        )
    {
        if !verify_on_disk(asset, &downloads).await? {
            let running = downloads
                .jobs
                .lock()
                .map_err(lock_err)?
                .values()
                .any(|job| {
                    job.repo == repo
                        && job.revision == revision
                        && asset.matches_job(job)
                        && transfer_active(&job.status)
                });
            if !running {
                missing.push(asset.file.clone());
            }
        }
    }
    let selection = Selection {
        repo: repo.clone(),
        revision: revision.clone(),
        primary: plan.primary,
        vision: vision_asset,
        acceleration: acceleration_asset,
        vision_enabled: vision.is_some(),
        acceleration_enabled: acceleration.is_some(),
    };
    if !selection.valid() {
        return Err("Invalid auxiliary pairing".into());
    }
    if downloads.closing.load(Ordering::Acquire) {
        return Err("The app is closing".into());
    }
    let prior = {
        let mut selections = downloads.auxiliary_selections.lock().map_err(lock_err)?;
        let prior = selections.clone();
        selections.retain(|saved| saved.primary.path != selection.primary.path);
        if selections.len() >= MAX_JOBS {
            selections.remove(0);
        }
        selections.push(selection);
        prior
    };
    if let Err(error) = downloads.persist() {
        *downloads.auxiliary_selections.lock().map_err(lock_err)? = prior;
        return Err(error);
    }
    for (index, file) in missing.into_iter().enumerate() {
        if let Err(error) = start_inner(
            downloads.clone(),
            client.clone(),
            directory.clone(),
            repo.clone(),
            file,
            revision.clone(),
            models.clone(),
            None,
            None,
            StartOptions {
                pinned_catalog: Some(&plan.catalog),
                allow_queue: true,
            },
        )
        .await
        {
            if index == 0 {
                *downloads.auxiliary_selections.lock().map_err(lock_err)? = prior;
                downloads.persist()?;
                return Err(error);
            }
            return Err(format!("{error}. The files already queued can still complete. Reopen this model to retry the remaining file."));
        }
    }
    Ok(())
}

pub fn profile(
    downloads: &Downloads,
    model_path: &str,
    models: &[LocalModel],
) -> Result<Value, String> {
    let path = Path::new(model_path);
    let model = models
        .iter()
        .find(|model| Path::new(&model.path) == path && !model.auxiliary)
        .ok_or("The selected model is no longer in the library")?;
    profile_for_model(downloads, model, models)
}

pub(crate) fn profile_for_model(downloads: &Downloads, model: &LocalModel, models: &[LocalModel]) -> Result<Value, String> {
    let path = Path::new(&model.path);
    let embedded = model.capabilities.embedded_mtp == Some(true);
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    let selection = downloads
        .auxiliary_selections
        .lock()
        .map_err(lock_err)?
        .iter()
        .rev()
        .find(|selection| selection.primary.path == canonical)
        .cloned();
    let selection = selection.filter(|selection| selection.primary.ready(downloads));
    let saved_vision = selection.as_ref().and_then(|saved| saved.vision.as_ref());
    let saved_acceleration = selection
        .as_ref()
        .and_then(|saved| saved.acceleration.as_ref());
    let (local_vision, local_acceleration) =
        if saved_vision.is_none() || (!embedded && saved_acceleration.is_none()) {
            local_recommendations(
                downloads,
                model,
                models,
                saved_vision.is_none(),
                !embedded && saved_acceleration.is_none(),
            )
        } else {
            (None, None)
        };
    let vision = match saved_vision {
        Some(asset) => asset.ready(downloads).then(|| asset.choice("vision")),
        None => local_vision,
    };
    let acceleration = match saved_acceleration {
        Some((kind, file)) => match file {
            Some(asset) => asset.ready(downloads).then(|| asset.choice(kind)),
            None => embedded.then(embedded_choice),
        },
        None => embedded.then(embedded_choice).or(local_acceleration),
    };
    Ok(
        json!({"visionEnabledByDefault":vision.is_some() && selection.as_ref().is_none_or(|saved| saved.vision_enabled),
        "accelerationEnabledByDefault":acceleration.is_some() && selection.as_ref().is_some_and(|saved| saved.acceleration_enabled),
        "vision":vision,"acceleration":acceleration}),
    )
}

struct Source {
    repo: String,
    revision: String,
    file: String,
}

fn local_source(downloads: &Downloads, model: &LocalModel) -> Option<Source> {
    let path = Path::new(&model.path);
    let files = crate::library::model_files(path).ok()?;
    let fingerprints: Vec<_> = files
        .iter()
        .map(|file| groups::safe_fingerprint(file))
        .collect::<Option<_>>()?;
    if let Some(receipt) = read_receipt(path) {
        let verified = receipt["source"] == "Hugging Face"
            && receipt["sizeBytes"] == model.size_bytes
            && verified_receipt(&receipt, &fingerprints);
        if verified {
            let (repo, revision, file) = (
                receipt["repo"].as_str()?,
                receipt["revision"].as_str()?,
                receipt["file"].as_str()?,
            );
            if validate_repo(repo).is_ok() && hex(revision, 40) && validate_file(file).is_ok() {
                return Some(Source {
                    repo: repo.into(),
                    revision: revision.into(),
                    file: file.into(),
                });
            }
        }
    }
    let jobs = downloads.jobs.lock().ok()?;
    let job = jobs.values().find(|job| {
        job.status == "completed"
            && job.source_url.is_none()
            && job.total_bytes == model.size_bytes
            && Path::new(&job.destination).canonicalize().ok().as_deref() == Some(path)
    })?;
    let verified = if model.split {
        downloads.groups.lock().ok()?.get(&job.id)?.completed(job)
    } else {
        downloads.verified_files.lock().ok()?.get(&job.id) == fingerprints.first()
    };
    verified.then(|| Source {
        repo: job.repo.clone(),
        revision: job.revision.clone(),
        file: job.file.clone(),
    })
}

fn local_recommendations(
    downloads: &Downloads,
    primary: &LocalModel,
    models: &[LocalModel],
    vision: bool,
    acceleration: bool,
) -> (Option<Choice>, Option<Choice>) {
    let Some(source) = local_source(downloads, primary) else {
        return (None, None);
    };
    let mut projectors = Vec::new();
    let mut drafts = Vec::new();
    let mut primary_header = None;
    for model in models {
        let kind = match model.role {
            ModelRole::Projector
                if vision && model.capabilities.image_input == Some(true) && !model.split =>
            {
                "vision"
            }
            ModelRole::Draft if acceleration => match model.capabilities.draft_method.as_deref() {
                Some(kind) => kind,
                None => continue,
            },
            _ => continue,
        };
        if model.error.is_some() || model.compatibility_error.is_some() {
            continue;
        }
        let Some(auxiliary) = local_source(downloads, model) else {
            continue;
        };
        if auxiliary.repo != source.repo || auxiliary.revision != source.revision {
            continue;
        }
        let Some(rank) = rank(&source.file, &auxiliary.file) else {
            continue;
        };
        if kind == "vision" && !rank.0 && !family(&auxiliary.file).is_empty() {
            continue;
        }
        if kind != "vision" {
            let Some(target) = primary_header
                .get_or_insert_with(|| gguf::read(Path::new(&primary.path)).ok())
                .as_ref()
            else {
                continue;
            };
            let Ok(draft) = gguf::read(Path::new(&model.path)) else {
                continue;
            };
            if gguf::validate_draft_compatibility(target, &draft, kind).is_err() {
                continue;
            }
        }
        let candidate = Candidate {
            choice: Choice {
                id: auxiliary.file,
                name: model.name.clone(),
                kind: kind.into(),
                size_bytes: model.size_bytes,
                local_path: Some(model.path.clone()),
                embedded: false,
            },
            asset: None,
            rank,
        };
        if kind == "vision" {
            projectors.push(candidate);
        } else {
            drafts.push(candidate);
        }
    }
    // Local-only recovery cannot establish which of several publisher models
    // a generic projector was built for, so require a matching family name.
    let best = |mut candidates: Vec<Candidate>, vision| {
        candidates.sort_by_key(|candidate| Reverse(candidate.rank));
        recommendation(&candidates, &source.file, vision, false, true)
            .and_then(|id| {
                candidates
                    .iter()
                    .find(|candidate| candidate.choice.id == id)
            })
            .map(|candidate| candidate.choice.clone())
    };
    (best(projectors, true), best(drafts, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hstudio-aux-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ranking_prefers_same_directory_then_quantization_and_refuses_ties() {
        let model = "variants/Gemma-12B-Q4_K_M.gguf";
        let preferred = "variants/mmproj-Gemma-12B-Q8_0.gguf";
        let distant = "mmproj-Gemma-12B-Q4_K_M.gguf";
        assert!(rank(model, preferred) > rank(model, distant));
        assert!(rank(model, "variants/mmproj-Gemma-12B-BF16.gguf") < rank(model, preferred));
        assert!(rank(model, "different/mmproj-Gemma-12B.gguf").is_none());
        assert!(rank(model, "variants/MTP/Gemma-12B-MTP-Q8_0.gguf").is_some());
        assert_eq!(
            candidate_kind("variants/Gemma-12B-mmproj-F16.gguf"),
            Some(true)
        );
        let candidate = |id: &str| Candidate {
            choice: Choice {
                id: id.into(),
                name: id.into(),
                kind: "vision".into(),
                size_bytes: 64,
                local_path: None,
                embedded: false,
            },
            asset: None,
            rank: rank(model, preferred).unwrap(),
        };
        assert_eq!(
            recommendation(&[candidate("first")], model, true, true, true),
            Some("first")
        );
        assert_eq!(
            recommendation(
                &[candidate("first"), candidate("second")],
                model,
                true,
                true,
                true
            ),
            None
        );
        assert_eq!(
            recommendation(&[candidate("first")], model, true, true, false),
            None
        );
    }

    #[tokio::test]
    async fn verified_association_survives_dismissed_downloads_and_rejects_a_changed_file() {
        let temp = Temp::new();
        let download = Downloads::load(&temp.0).unwrap();
        let path = temp.0.join("model.gguf");
        let content = b"verified fixture";
        std::fs::write(&path, content).unwrap();
        let mut asset = Asset {
            file: "model.gguf".into(),
            sha256: format!("{:x}", Sha256::digest(content)),
            size_bytes: content.len() as u64,
            path: path.clone(),
            parts: vec![],
            verified: vec![],
        };
        assert!(!asset.ready(&download));
        assert!(verify_on_disk(&mut asset, &download).await.unwrap());
        download
            .auxiliary_selections
            .lock()
            .unwrap()
            .push(Selection {
                repo: "fixture/project".into(),
                revision: "a".repeat(40),
                primary: asset,
                vision: None,
                acceleration: None,
                vision_enabled: false,
                acceleration_enabled: false,
            });
        download.persist().unwrap();
        let reopened = Downloads::load(&temp.0).unwrap();
        assert!(reopened.jobs.lock().unwrap().is_empty());
        let mut primary = reopened.auxiliary_selections.lock().unwrap()[0]
            .primary
            .clone();
        assert!(primary.ready(&reopened));
        let replacement = b"changed content!";
        assert_eq!(content.len(), replacement.len());
        std::fs::write(&path, replacement).unwrap();
        let handle = std::fs::File::options().write(true).open(&path).unwrap();
        handle
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(60)),
            )
            .unwrap();
        assert!(!primary.ready(&reopened));
        assert!(verify_on_disk(&mut primary, &reopened)
            .await
            .unwrap_err()
            .contains("SHA-256"));
        assert_eq!(std::fs::read(path).unwrap(), replacement);
    }

    #[tokio::test]
    async fn queued_download_can_pause_without_waiting_for_another_transfer() {
        let downloads = Downloads::default();
        let active = AtomicBool::new(false);
        let _first = transfer_slot(&downloads, &active).await.unwrap();
        let second = transfer_slot(&downloads, &active).await.unwrap();
        let cancel = AtomicBool::new(true);
        assert!(tokio::time::timeout(
            Duration::from_millis(250),
            transfer_slot(&downloads, &cancel)
        )
        .await
        .unwrap()
        .unwrap_err()
        .contains("paused"));
        drop(second);
        assert!(tokio::time::timeout(
            Duration::from_millis(250),
            transfer_slot(&downloads, &active)
        )
        .await
        .unwrap()
        .is_ok());
    }

    #[tokio::test]
    #[ignore = "Checks the live Hugging Face catalog and downloads only bounded GGUF headers"]
    async fn publisher_model_resolves_vision_and_external_mtp_separately() {
        let temp = Temp::new();
        let downloads = Downloads::default();
        let client = Client::new();
        let repo = "HauhauCS/Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced";
        let catalog = repository(&client, repo, None).await.unwrap();
        let revision = catalog["revision"].as_str().unwrap();
        let plan = discover(
            &downloads,
            &client,
            &temp.0,
            repo,
            "Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced-Q4_K_M.gguf",
            revision,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(
            plan["vision"]["recommended"],
            "mmproj-Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced-BF16.gguf",
            "{plan}"
        );
        assert_eq!(
            plan["acceleration"]["recommended"], "mtp-gemma-4-12B-it.gguf",
            "{plan}"
        );
    }

    #[tokio::test]
    #[ignore = "Uses HSTUDIO_TEST_SMOLVLM and downloads its projector into an isolated directory"]
    async fn live_download_adds_only_the_projector_and_persists_the_pair() {
        let source = PathBuf::from(
            std::env::var_os("HSTUDIO_TEST_SMOLVLM")
                .expect("Set HSTUDIO_TEST_SMOLVLM to the existing SmolVLM-500M-Instruct-Q8_0.gguf"),
        );
        let temp = Temp::new();
        let client = Client::new();
        let repo = "ggml-org/SmolVLM-500M-Instruct-GGUF";
        let file = "SmolVLM-500M-Instruct-Q8_0.gguf";
        let revision = "72e986006ef53e37cdd3f6d4241c90b0f01df376";
        let directory = temp.0.join("models");
        let target = directory.join(repo.replace('/', "--")).join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(&source, &target).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.download_directory = directory.to_string_lossy().into();
        settings.model_directories = vec![settings.download_directory.clone()];
        let scanned = crate::library::scan(&settings).models;
        let downloads = Arc::new(Downloads::load(&temp.0).unwrap());
        let plan = discover(
            &downloads, &client, &directory, repo, file, revision, &scanned,
        )
        .await
        .unwrap();
        let projector = plan["vision"]["recommended"]
            .as_str()
            .expect("The catalog has a projector")
            .to_owned();
        start_bundle(
            downloads.clone(),
            client,
            directory,
            repo.into(),
            file.into(),
            revision.into(),
            Some(projector.clone()),
            None,
            scanned,
        )
        .await
        .unwrap();
        let job = tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                let jobs = downloads
                    .jobs
                    .lock()
                    .unwrap()
                    .values()
                    .cloned()
                    .collect::<Vec<_>>();
                assert_eq!(jobs.len(), 1);
                let job = &jobs[0];
                assert_eq!(job.file, projector);
                assert_ne!(job.status, "failed", "{:?}", job.error);
                if job.status == "completed"
                    && !downloads
                        .cancellations
                        .lock()
                        .unwrap()
                        .contains_key(&job.id)
                {
                    break job.clone();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        remove(downloads, job.id, |_| {}).await.unwrap();
        let reopened = Downloads::load(&temp.0).unwrap();
        assert!(reopened.jobs.lock().unwrap().is_empty());
        let profiles = profile(
            &reopened,
            target.to_str().unwrap(),
            &crate::library::scan(&settings).models,
        )
        .unwrap();
        assert_eq!(profiles["visionEnabledByDefault"], true, "{profiles}");
        assert_eq!(profiles["vision"]["id"], projector);
        assert_eq!(profiles["accelerationEnabledByDefault"], false);
    }
}
