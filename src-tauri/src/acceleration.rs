//! Optional, private inference modules. No SDK, administrator install, user model load
//! or provider restart is performed by this manager.
#[path = "acceleration_archive.rs"]
mod archive;
#[path = "acceleration_host.rs"]
mod host;

use crate::settings::Settings;
use fs2::FileExt;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccelerationCandidate {
    pub id: String,
    pub backend: String,
    pub title: String,
    pub description: String,
    pub download_bytes: u64,
    pub device_names: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccelerationStatus {
    pub phase: String,
    pub candidate: Option<AccelerationCandidate>,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub message: Option<String>,
    pub restart_required: bool,
}
impl Default for AccelerationStatus {
    fn default() -> Self {
        Self {
            phase: "unavailable".into(),
            candidate: None,
            downloaded_bytes: 0,
            total_bytes: 0,
            message: None,
            restart_required: false,
        }
    }
}
#[derive(Clone, Deserialize)]
struct Asset {
    sha256: String,
    size: u64,
}
#[derive(Deserialize)]
struct AssetLock {
    tag: String,
    commit: String,
    assets: BTreeMap<String, Asset>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CudaVariant {
    version: String,
    directory: String,
    library: String,
    minimum_driver_api: u32,
    min_compute: [u32; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    max_compute_major: Option<u32>,
}
#[derive(Clone)]
struct Package {
    name: String,
    asset: Asset,
    role: &'static str,
}
#[derive(Clone)]
struct Plan {
    candidate: AccelerationCandidate,
    packages: Vec<Package>,
    variant: Option<CudaVariant>,
    reused: Vec<host::ExistingLibrary>,
}
#[derive(Default)]
struct Shared {
    status: Mutex<AccelerationStatus>,
    active: AtomicBool,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    last: Mutex<Option<(String, Instant)>>,
}
#[derive(Clone, Default)]
pub(crate) struct AccelerationManager {
    shared: Arc<Shared>,
}

impl AccelerationManager {
    pub(crate) fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Acquire)
    }
    pub(crate) async fn prepare_close(&self) -> Result<(), String> {
        self.cancel();
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.is_active() {
            if Instant::now() >= deadline {
                return Err("Acceleration setup is still finishing. Wait a moment and try closing hStudio again.".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }
    pub(crate) async fn status(
        &self,
        data_dir: &Path,
        resources: &Path,
        settings: &Settings,
    ) -> Result<AccelerationStatus, String> {
        if self.shared.active.load(Ordering::Acquire) {
            return Ok(self.snapshot());
        }
        let key = format!(
            "{}|{}|{}|{}",
            data_dir.display(),
            resources.display(),
            settings.runner_path,
            settings.device
        );
        if self
            .shared
            .last
            .lock()
            .map_err(|_| "Acceleration state unavailable")?
            .as_ref()
            .is_some_and(|(previous, time)| {
                previous == &key && time.elapsed() < Duration::from_secs(30)
            })
        {
            return Ok(self.snapshot());
        }
        let data = data_dir.to_owned();
        let resources = resources.to_owned();
        let settings = settings.clone();
        let detected = tokio::task::spawn_blocking(move || detect(&data, &resources, &settings, None))
            .await
            .map_err(|e| e.to_string())??;
        if !self.shared.active.load(Ordering::Acquire) {
            let mut status = self
                .shared
                .status
                .lock()
                .map_err(|_| "Acceleration state unavailable")?;
            if status.phase != "error" {
                *status = match detected {
                    Detection::Unavailable => AccelerationStatus::default(),
                    Detection::Ready(candidate) => AccelerationStatus {
                        phase: "ready".into(),
                        candidate: Some(candidate),
                        ..Default::default()
                    },
                    Detection::Available(plan) => AccelerationStatus {
                        phase: "available".into(),
                        total_bytes: plan.candidate.download_bytes,
                        candidate: Some(plan.candidate),
                        ..Default::default()
                    },
                };
            }
            *self
                .shared
                .last
                .lock()
                .map_err(|_| "Acceleration state unavailable")? = Some((key, Instant::now()));
        }
        Ok(self.snapshot())
    }
    pub(crate) async fn start(
        &self,
        data_dir: PathBuf,
        resources: PathBuf,
        settings: Settings,
        candidate_id: String,
    ) -> Result<AccelerationStatus, String> {
        // Register cancellation while holding the same lock used by cancel(),
        // before the potentially slow hardware and runtime probes begin.
        let cancel = {
            let mut pending = self
                .shared
                .cancel
                .lock()
                .map_err(|_| "Acceleration state unavailable")?;
            if self
                .shared
                .active
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err("Acceleration setup is already running".into());
            }
            let cancel = Arc::new(AtomicBool::new(false));
            *pending = Some(cancel.clone());
            cancel
        };
        let data = data_dir.clone();
        let base = resources.clone();
        let detection_cancel=cancel.clone();
        let detected = tokio::task::spawn_blocking(move || detect(&data, &base, &settings, Some(&detection_cancel)))
            .await
            .map_err(|e| e.to_string());
        if cancel.load(Ordering::Relaxed) {
            self.finish_job();
            return Err("Acceleration setup cancelled".into());
        }
        let plan = match detected {
            Ok(Ok(Detection::Available(plan))) if plan.candidate.id == candidate_id => plan,
            Ok(Ok(Detection::Ready(candidate))) if candidate.id == candidate_id => {
                self.update(|status| {
                    *status = AccelerationStatus {
                        phase: "ready".into(),
                        candidate: Some(candidate),
                        ..Default::default()
                    }
                });
                self.finish_job();
                return Ok(self.snapshot());
            }
            result => {
                self.finish_job();
                return Err(match result {Ok(Err(error))|Err(error)=>error,_=>"This acceleration option is no longer available. Check the GPU driver and try again.".into()});
            }
        };
        self.update(|status| {
            *status = AccelerationStatus {
                phase: "downloading".into(),
                candidate: Some(plan.candidate.clone()),
                total_bytes: plan.candidate.download_bytes,
                ..Default::default()
            }
        });
        let manager = self.clone();
        tokio::spawn(async move {
            let result = manager.install(&data_dir, &resources, &plan, &cancel).await;
            manager.update(|status| match result {
                Ok(()) => {
                    status.phase = "ready".into();
                    status.downloaded_bytes = status.total_bytes;
                    status.message = None;
                    status.restart_required = true;
                }
                Err(_error) if cancel.load(Ordering::Relaxed) => {
                    status.phase = "available".into();
                    status.message = None;
                    status.downloaded_bytes = 0;
                    status.restart_required = false;
                }
                Err(error) => {
                    status.phase = "error".into();
                    status.message = Some(error.chars().take(1500).collect());
                    status.restart_required = false;
                }
            });
            manager.finish_job();
            if let Ok(mut last) = manager.shared.last.lock() {
                *last = None;
            }
        });
        Ok(self.snapshot())
    }
    fn finish_job(&self) {
        // Clear the flag before releasing ownership; otherwise a new job could
        // register its flag only for the finishing job to erase it.
        if let Ok(mut flag) = self.shared.cancel.lock() {
            *flag = None;
        }
        self.shared.active.store(false, Ordering::Release);
    }
    pub(crate) fn cancel(&self) -> AccelerationStatus {
        if let Ok(cancel) = self.shared.cancel.lock() {
            if let Some(cancel) = cancel.as_ref() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        self.snapshot()
    }
    fn snapshot(&self) -> AccelerationStatus {
        self.shared
            .status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default()
    }
    fn update(&self, update: impl FnOnce(&mut AccelerationStatus)) {
        if let Ok(mut status) = self.shared.status.lock() {
            update(&mut status);
        }
    }
    async fn install(
        &self,
        data_dir: &Path,
        resources: &Path,
        plan: &Plan,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let root = acceleration_root(data_dir)?;
        let lock_path = root.join("install.lock");
        match fs::symlink_metadata(&lock_path) {
            Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
                return Err("Acceleration setup lock is not an ordinary file".into())
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error.to_string())
            }
            _ => {}
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| e.to_string())?;
        lock.try_lock_exclusive().map_err(|_| {
            "Another hStudio window is preparing acceleration. Wait for it to finish.".to_owned()
        })?;
        let (base, base_manifest, key) = baseline(resources)?;
        let key_root = root.join(&key);
        private_dir(&key_root)?;
        let generations = key_root.join("generations");
        private_dir(&generations)?;
        cleanup_incomplete(&root, &generations)?;
        let id = uuid::Uuid::new_v4().to_string();
        let stage = generations.join(format!(".stage-{id}"));
        let published = generations.join(&id);
        private_dir(&stage)?;
        let runtime = stage.join("runtimes");
        private_dir(&runtime)?;
        let outcome=async {
            let cache_data=data_dir.to_owned();let cache_resources=resources.to_owned();let flag=cancel.clone();
            let previous=tokio::task::spawn_blocking(move||->Result<Option<PathBuf>,String>{archive::cancelled(&flag)?;let previous=cached_resources(&cache_data,&cache_resources).map(|p|p.join("runtimes"));archive::cancelled(&flag)?;Ok(previous)}).await.map_err(|e|e.to_string())??;
            let seed=previous.as_deref().unwrap_or(&base); let mut manifest=read_manifest(seed)?;
            let copied_seed=seed.to_owned();let copied_runtime=runtime.clone();let flag=cancel.clone();
            tokio::task::spawn_blocking(move||copy_tree(&copied_seed,&copied_runtime,&flag)).await.map_err(|e|e.to_string())??;
            let cache=root.join("downloads");private_dir(&cache)?;let mut transferred=0;
            for package in &plan.packages {
                let file=self.download(package,&cache,transferred,cancel).await?;transferred+=package.asset.size;
                self.update(|s|{s.phase="installing".into();s.downloaded_bytes=transferred;});
                let unpack=stage.join(format!("unpack-{}",uuid::Uuid::new_v4()));private_dir(&unpack)?;
                let task_package=package.clone();let output=runtime.clone();let flag=cancel.clone();let variant=plan.variant.clone();let un=unpack.clone();
                let result=tokio::task::spawn_blocking(move||{let entries=archive::extract(&file,&un,&flag)?;merge(&output,&un,&entries,&task_package,variant.as_ref(),&flag)}).await.map_err(|e|e.to_string())?;
                let _=fs::remove_dir_all(&unpack);result?;
                let packages=manifest.get_mut("packages").and_then(Value::as_array_mut);
                if let Some(packages)=packages{packages.retain(|p|p["name"]!=package.name);packages.push(json!({"name":package.name,"sha256":package.asset.sha256,"size":package.asset.size}));}
            }
            if !plan.reused.is_empty(){
                let reused=plan.reused.clone();let output=runtime.join(&plan.variant.as_ref().ok_or("Missing CUDA variant")?.directory);let flag=cancel.clone();
                tokio::task::spawn_blocking(move||->Result<(),String>{for existing in reused{host::copy_existing(&existing,&output.join(&existing.name),&flag)?;}Ok(())}).await.map_err(|e|e.to_string())??;
            }
            let mut backends=manifest["backends"].as_array().cloned().unwrap_or_else(||vec![json!("cpu"),json!("vulkan")]);if !backends.contains(&json!(plan.candidate.backend)){backends.push(json!(plan.candidate.backend));}manifest["backends"]=json!(backends);manifest["backend"]=json!("dynamic");
            if let Some(variant)=&plan.variant {
                let mut variants=manifest["cudaVariants"].as_array().cloned().unwrap_or_default();variants.retain(|v|v["version"]!=variant.version);variants.push(serde_json::to_value(variant).map_err(|e|e.to_string())?);manifest["cudaVariants"]=json!(variants);
                let license=cuda_license(&variant.version).ok_or("Missing CUDA licence")?;private_dir(&runtime.join("licenses"))?;fs::write(runtime.join("licenses").join(format!("NVIDIA-CUDA-{}-EULA.txt",variant.version)),license).map_err(|e|e.to_string())?;
            }
            let output=runtime.clone();let flag=cancel.clone();
            let files=tokio::task::spawn_blocking(move||inventory_cancelled(&output,&flag)).await.map_err(|e|e.to_string())??;
            manifest["files"]=json!(files);manifest["hStudioAcceleration"]=json!({"baseKey":key,"candidate":plan.candidate.id});
            fs::write(runtime.join("runtime-manifest.json"),serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
            let binary=runtime.join(executable());let settings=Settings::default();let backend=plan.candidate.backend.clone();let flag=cancel.clone();
            tokio::task::spawn_blocking(move||->Result<(),String>{archive::cancelled(&flag)?;if !backend_available(&binary,&backend,&settings,&flag)?{return Err("The downloaded acceleration could not initialize on this GPU. The current provider remains available.".into());}Ok(())}).await.map_err(|e|e.to_string())??;
            archive::cancelled(cancel)?;
            let output=runtime.clone();let verify_key=key.clone();let flag=cancel.clone();
            tokio::task::spawn_blocking(move||{archive::cancelled(&flag)?;validate_runtime_cancelled(&output,&verify_key,&base_manifest,&flag)}).await.map_err(|e|e.to_string())??;
            archive::cancelled(cancel)?;
            fs::rename(&stage,&published).map_err(|e|e.to_string())?;
            let pointer=root.join(&key).join("current.json");let temporary=pointer.with_extension(format!("{}.tmp",uuid::Uuid::new_v4()));
            fs::write(&temporary,serde_json::to_vec(&json!({"generation":id,"baseKey":key})).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
            // The pointer is replaced only after the complete staged generation
            // works. Existing workers retain their immutable generation paths.
            replace_pointer(&temporary,&pointer)?;
            Ok(())
        }.await;
        if outcome.is_err() {
            let _ = fs::remove_dir_all(&stage);
            let _ = fs::remove_dir_all(&published);
        }
        let _ = FileExt::unlock(&lock);
        outcome
    }
    async fn download(
        &self,
        package: &Package,
        cache: &Path,
        before: u64,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PathBuf, String> {
        archive::cancelled(cancel)?;
        self.update(|s| {
            s.phase = "downloading".into();
            s.downloaded_bytes = before;
        });
        let final_path = cache.join(format!("{}-{}", package.asset.sha256, package.name));
        let verify_path = final_path.clone();
        let expected = package.asset.sha256.clone();
        let expected_size = package.asset.size;
        let flag = cancel.clone();
        let already_verified = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            archive::cancelled(&flag)?;
            Ok(
                regular_file(&verify_path).is_ok_and(|m| m.len() == expected_size)
                    && hash_cancelled(&verify_path, &flag)? == expected,
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        if already_verified {
            self.update(|s| s.downloaded_bytes = before + package.asset.size);
            return Ok(final_path);
        }
        let temporary = cache.join(format!("download-{}.part", uuid::Uuid::new_v4()));
        let result=async {
            let client=reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(600)).build().map_err(|_|"Cannot prepare acceleration download")?;
            let tag=asset_lock()?.tag;let mut url=format!("https://github.com/ggml-org/llama.cpp/releases/download/{tag}/{}",package.name);
            let mut response=None;
            for _ in 0..=5 {
                let parsed=url::Url::parse(&url).map_err(|_|"Invalid acceleration URL")?;
                if parsed.scheme()!="https" || !["github.com","release-assets.githubusercontent.com","objects.githubusercontent.com"].contains(&parsed.host_str().unwrap_or("")){return Err("Invalid acceleration download origin".into());}
                let received=cancellable(client.get(parsed).send(),cancel).await?.map_err(|_|"Could not download acceleration components. Check the connection and retry.")?;
                if received.status().is_redirection(){let next=received.headers().get(reqwest::header::LOCATION).and_then(|v|v.to_str().ok()).ok_or("Invalid acceleration redirect")?;url=received.url().join(next).map_err(|_|"Invalid acceleration redirect")?.to_string();continue;}
                response=Some(received);break;
            }
            let response=response.ok_or("Too many acceleration download redirects")?;if !response.status().is_success(){return Err(format!("Acceleration download returned HTTP {}",response.status().as_u16()));}
            if response.content_length().is_some_and(|size|size!=package.asset.size){return Err("Acceleration download size does not match its pinned release".into());}
            let mut file=tokio::fs::OpenOptions::new().write(true).create_new(true).open(&temporary).await.map_err(|e|e.to_string())?;
            let mut stream=response.bytes_stream();let mut digest=Sha256::new();let mut size=0u64;
            while let Some(chunk)=cancellable(stream.next(),cancel).await? {
                let chunk=chunk.map_err(|_|"Acceleration download was interrupted. Retry to continue setup.")?;size+=chunk.len() as u64;if size>package.asset.size{return Err("Acceleration download exceeds its pinned size".into());}digest.update(&chunk);
                tokio::io::AsyncWriteExt::write_all(&mut file,&chunk).await.map_err(|e|e.to_string())?;self.update(|s|{s.phase="downloading".into();s.downloaded_bytes=before+size;});
            }
            tokio::io::AsyncWriteExt::flush(&mut file).await.map_err(|e|e.to_string())?;drop(file);
            if size!=package.asset.size || format!("{:x}",digest.finalize())!=package.asset.sha256{return Err("Acceleration download failed integrity verification".into());}
            if final_path.exists(){fs::remove_file(&final_path).map_err(|e|e.to_string())?;}fs::rename(&temporary,&final_path).map_err(|e|e.to_string())?;Ok(final_path)
        }.await;
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

async fn cancellable<F: std::future::Future>(
    future: F,
    cancel: &AtomicBool,
) -> Result<F::Output, String> {
    tokio::pin!(future);
    tokio::select! {value=&mut future=>Ok(value),_ = async{while !cancel.load(Ordering::Relaxed){tokio::time::sleep(Duration::from_millis(100)).await;}}=>Err("Acceleration setup cancelled".into())}
}
enum Detection {
    Unavailable,
    Available(Plan),
    Ready(AccelerationCandidate),
}
fn detect(data: &Path, resources: &Path, settings: &Settings, cancel: Option<&AtomicBool>) -> Result<Detection, String> {
    if let Some(cancel)=cancel {archive::cancelled(cancel)?;}
    if !settings.runner_path.is_empty() || settings.device == "none" || cfg!(target_os = "macos") {
        return Ok(Detection::Unavailable);
    }
    let (base, manifest, _) = baseline(resources)?;
    if manifest["backend"] != "dynamic" {
        return Ok(Detection::Unavailable);
    }
    let lock = asset_lock()?;
    let active = cached_resources(data, resources)
        .map(|root| root.join("runtimes"))
        .unwrap_or(base);
    let binary = active.join(executable());
    let available = host::probe_runtime(&binary, settings, cancel).unwrap_or_default();
    if let Some(cancel)=cancel {archive::cancelled(cancel)?;}
    let candidate = if let Some(compatibility) = crate::cuda_compat::query() {
        cuda_plan(&lock, &compatibility)?
    } else if cfg!(windows) && host::intel_gpu_ready() {
        Some(plan_for(&lock, "sycl", None, vec!["Intel GPU".into()])?)
    } else if !available
        .lines()
        .any(|line| line.trim_start().starts_with("Vulkan"))
        && host::hip_gpu_ready()
    {
        Some(plan_for(&lock, "hip", None, vec!["AMD GPU".into()])?)
    } else {
        None
    };
    let Some(plan) = candidate else {
        return Ok(Detection::Unavailable);
    };
    if output_has_backend(&available, &plan.candidate.backend) {
        let devices=crate::runner::runtime_selection::parse_devices(&available)?;
        let report=crate::runner::runtime_selection::verified_report(&binary,settings,devices,None,cancel);
        if let Some(cancel)=cancel {archive::cancelled(cancel)?;}
        // An already installed module stays installed during temporary memory
        // pressure. Reinstalling identical files cannot resolve a busy GPU.
        // Its device report still distinguishes inconclusive from verified.
        let _=report.backend_verification(&plan.candidate.backend)?;
        Ok(Detection::Ready(plan.candidate))
    } else {
        Ok(Detection::Available(plan))
    }
}
fn asset_lock() -> Result<AssetLock, String> {
    let lock: AssetLock = serde_json::from_str(include_str!("../../runtime.assets.lock.json"))
        .map_err(|e| e.to_string())?;
    let engine: Value =
        serde_json::from_str(include_str!("../../runtime.lock.json")).map_err(|e| e.to_string())?;
    if lock.commit != engine["commit"] || lock.tag != engine["tag"] {
        return Err("Acceleration package lock does not match the provider".into());
    }
    Ok(lock)
}
fn cuda_plan(
    lock: &AssetLock,
    hardware: &crate::cuda_compat::CudaCompatibility,
) -> Result<Option<Plan>, String> {
    let windows = cfg!(windows);
    let variants = [
        CudaVariant {
            version: if windows { "12.4" } else { "12.8" }.into(),
            directory: "cuda/12".into(),
            library: format!(
                "cuda/12/{}",
                if windows {
                    "ggml-cuda.dll"
                } else {
                    "libggml-cuda.so"
                }
            ),
            minimum_driver_api: if windows { 12040 } else { 12080 },
            min_compute: [5, 0],
            max_compute_major: Some(if windows { 9 } else { 12 }),
        },
        CudaVariant {
            version: "13.4".into(),
            directory: "cuda/13".into(),
            library: format!(
                "cuda/13/{}",
                if windows {
                    "ggml-cuda.dll"
                } else {
                    "libggml-cuda.so"
                }
            ),
            minimum_driver_api: 13040,
            min_compute: [7, 5],
            max_compute_major: None,
        },
    ];
    let Some(variant) = variants.into_iter().rev().find(|variant| {
        hardware.driver_version >= variant.minimum_driver_api
            && !hardware.devices.is_empty()
            && hardware.devices.iter().all(|d| {
                [d.compute_major, d.compute_minor] >= variant.min_compute
                    && variant
                        .max_compute_major
                        .is_none_or(|max| d.compute_major <= max)
            })
    }) else {
        return Ok(None);
    };
    Ok(Some(plan_for(
        lock,
        "cuda",
        Some(variant),
        hardware.devices.iter().map(|d| d.name.clone()).collect(),
    )?))
}
fn plan_for(
    lock: &AssetLock,
    backend: &str,
    variant: Option<CudaVariant>,
    names: Vec<String>,
) -> Result<Plan, String> {
    let platform = if cfg!(windows) { "win" } else { "ubuntu" };
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    let suffix = variant
        .as_ref()
        .map(|v| format!("cuda-{}", v.version))
        .unwrap_or_else(|| {
            if backend == "hip" {
                "rocm-10.0".into()
            } else {
                backend.into()
            }
        });
    let name = format!("llama-{}-bin-{platform}-{suffix}-x64.{extension}", lock.tag);
    let mut packages = vec![package(
        lock,
        name,
        if backend == "cuda" { "cuda" } else { "backend" },
    )?];
    let mut reused = vec![];
    if let Some(variant) = &variant {
        reused = host::existing_cuda_libraries(&variant.version);
        if reused.len() != 3 {
            reused.clear();
            let name = if cfg!(windows) {
                format!("cudart-llama-bin-win-cuda-{}-x64.zip", variant.version)
            } else {
                format!(
                    "cudart-llama-{}-bin-ubuntu-cuda-{}-x64.tar.gz",
                    lock.tag, variant.version
                )
            };
            packages.push(package(lock, name, "cuda-runtime")?);
        }
    }
    let title = match backend {
        "cuda" => "NVIDIA CUDA acceleration",
        "hip" => "AMD HIP acceleration",
        _ => "Intel SYCL acceleration",
    }
    .to_owned();
    let candidate = AccelerationCandidate {
        id: format!(
            "{backend}-{}",
            variant
                .as_ref()
                .map(|v| v.version.as_str())
                .unwrap_or("pinned")
        ),
        backend: backend.into(),
        title,
        description: if reused.is_empty() {
            "Prepare the compatible GPU component for this computer. The current provider remains available.".into()
        } else {
            "Use the compatible CUDA libraries already installed on this computer and prepare the provider component.".into()
        },
        download_bytes: packages.iter().map(|p| p.asset.size).sum(),
        device_names: names,
    };
    Ok(Plan {
        candidate,
        packages,
        variant,
        reused,
    })
}
fn package(lock: &AssetLock, name: String, role: &'static str) -> Result<Package, String> {
    let asset = lock
        .assets
        .get(&name)
        .cloned()
        .ok_or("Acceleration package is missing from its lock")?;
    if asset.sha256.len() != 64
        || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || asset.size == 0
        || asset.size > 1536 * 1024 * 1024
    {
        return Err("Invalid acceleration package lock".into());
    }
    Ok(Package { name, asset, role })
}
fn executable() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}
fn cuda_license(version: &str) -> Option<&'static [u8]> {
    match version {
        "12.4" => Some(include_bytes!(
            "../../scripts/licenses/NVIDIA-CUDA-12.4-EULA.txt"
        )),
        "12.8" => Some(include_bytes!(
            "../../scripts/licenses/NVIDIA-CUDA-12.8-EULA.txt"
        )),
        "13.4" => Some(include_bytes!(
            "../../scripts/licenses/NVIDIA-CUDA-13.4-EULA.txt"
        )),
        _ => None,
    }
}
fn output_has_backend(output: &str, backend: &str) -> bool {
    let prefix = match backend {
        "cuda" => "CUDA",
        "hip" => "ROCm",
        "sycl" => "SYCL",
        _ => return false,
    };
    output
        .split_once("Available devices:")
        .is_some_and(|(_, report)| {
            report.lines().any(|line| {
                line.strip_prefix("  ")
                    .and_then(|line| line.split_once(':'))
                    .is_some_and(|(id, _)| {
                        id.strip_prefix(prefix)
                            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    })
            })
        })
}
fn backend_available(binary: &Path, backend: &str, settings: &Settings, cancel: &AtomicBool) -> Result<bool, String> {
    let output = host::probe_runtime(binary, settings, Some(cancel))?;
    if !output_has_backend(&output, backend) { return Ok(false); }
    let devices = crate::runner::runtime_selection::parse_devices(&output)?;
    let report = crate::runner::runtime_selection::verified_report(binary, settings, devices, None, Some(cancel));
    archive::cancelled(cancel)?;
    if report.has_verified_backend(backend) { return Ok(true); }
    report.backend_verification(backend)?;
    Err("The GPU workload check could not finish. Free GPU memory or wait for other GPU work to finish, then retry. The current provider remains available.".into())
}

fn acceleration_root(data: &Path) -> Result<PathBuf, String> {
    let root = data.join("acceleration");
    private_dir(&root)?;
    Ok(root)
}
fn cleanup_incomplete(root: &Path, generations: &Path) -> Result<(), String> {
    // The exclusive install lock is held. Published UUID generations can still
    // be in use by an owner process, so only unpublished staging is removed.
    for entry in fs::read_dir(generations)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if entry.file_name().to_string_lossy().starts_with(".stage-") {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("downloads")) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".part") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}
fn private_dir(path: &Path) -> Result<(), String> {
    if path.exists()
        && fs::symlink_metadata(path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
    {
        return Err("Acceleration directory must not be a symbolic link".into());
    }
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn regular_file(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Acceleration resources must be regular files".into());
    }
    Ok(metadata)
}
fn read_manifest(root: &Path) -> Result<Value, String> {
    let path = root.join("runtime-manifest.json");
    if regular_file(&path)?.len() > 256 * 1024 {
        return Err("Acceleration manifest exceeds its size limit".into());
    }
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
fn baseline(resources: &Path) -> Result<(PathBuf, Value, String), String> {
    let root = resources.join("runtimes");
    let manifest = read_manifest(&root)?;
    let lock = asset_lock()?;
    if manifest["commit"] != lock.commit {
        return Err("Bundled provider does not match its acceleration components".into());
    }
    let stable = json!({"commit":manifest["commit"],"recipeVersion":manifest["recipeVersion"],"platform":manifest["platform"],"arch":manifest["arch"],"backend":manifest["backend"],"files":manifest["files"]});
    let key = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&stable).map_err(|e| e.to_string())?)
    );
    Ok((root, manifest, key))
}

fn replace_pointer(source: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let source: Vec<_> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let target: Vec<_> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe {
            MoveFileExW(
                source.as_ptr(),
                target.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(
                "Cannot activate the prepared acceleration. Close other setup windows and retry."
                    .into(),
            );
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(source, target).map_err(|e| e.to_string())
    }
}
fn hash(path: &Path) -> Result<String, String> {
    hash_cancelled(path, &AtomicBool::new(false))
}
fn hash_cancelled(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        archive::cancelled(cancel)?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
fn copy_file(source: &Path, target: &Path, cancel: &AtomicBool) -> Result<(), String> {
    use std::io::Write;
    let metadata = regular_file(source)?;
    let mut input = fs::File::open(source).map_err(|e| e.to_string())?;
    let mut output = fs::File::create(target).map_err(|e| e.to_string())?;
    let mut buffer = [0u8; 65536];
    loop {
        archive::cancelled(cancel)?;
        let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        output
            .write_all(&buffer[..count])
            .map_err(|e| e.to_string())?;
    }
    output.flush().map_err(|e| e.to_string())?;
    fs::set_permissions(target, metadata.permissions()).map_err(|e| e.to_string())?;
    Ok(())
}
fn copy_tree(source: &Path, target: &Path, cancel: &AtomicBool) -> Result<(), String> {
    private_dir(target)?;
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .max_depth(12)
    {
        archive::cancelled(cancel)?;
        let entry = entry.map_err(|e| e.to_string())?;
        let relative = entry
            .path()
            .strip_prefix(source)
            .map_err(|e| e.to_string())?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let out = target.join(relative);
        if entry.file_type().is_dir() {
            private_dir(&out)?;
        } else if entry.file_type().is_file() {
            let size = regular_file(entry.path())?.len();
            if size > 2 * 1024 * 1024 * 1024 {
                return Err("Acceleration resource exceeds its size limit".into());
            }
            copy_file(entry.path(), &out, cancel)?;
        } else {
            return Err("Acceleration resources cannot contain symbolic links".into());
        }
    }
    Ok(())
}
#[cfg(test)]
fn inventory(root: &Path) -> Result<BTreeMap<String, String>, String> {
    inventory_cancelled(root, &AtomicBool::new(false))
}
fn inventory_cancelled(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .max_depth(12)
    {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err("Acceleration resources contain a symbolic link".into());
        }
        let name = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("Invalid acceleration path")?
            .replace('\\', "/");
        if name == "runtime-manifest.json" || name == ".gitkeep" {
            continue;
        }
        if files.len() >= 1024 {
            return Err("Acceleration runtime contains too many files".into());
        }
        archive::cancelled(cancel)?;
        files.insert(name, hash_cancelled(entry.path(), cancel)?);
    }
    Ok(files)
}
fn merge(
    root: &Path,
    unpacked: &Path,
    entries: &[PathBuf],
    package: &Package,
    variant: Option<&CudaVariant>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    for relative in entries {
        archive::cancelled(cancel)?;
        let name = relative
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or("Invalid acceleration file")?;
        let source = unpacked.join(relative);
        if ["LICENSE", "LICENCE", "NOTICE", "COPYING"]
            .iter()
            .any(|prefix| name.to_ascii_uppercase().starts_with(prefix))
        {
            let dir = root.join("licenses").join(&package.name);
            private_dir(&dir)?;
            fs::copy(source, dir.join(name)).map_err(|e| e.to_string())?;
            continue;
        }
        let base = root.join(name);
        let target = match package.role {
            "cuda" => {
                if name
                    != if cfg!(windows) {
                        "ggml-cuda.dll"
                    } else {
                        "libggml-cuda.so"
                    }
                {
                    if cfg!(windows) && base.is_file() && hash(&base)? != hash(&source)? {
                        return Err(format!("Provider component ABI mismatch: {name}"));
                    }
                    continue;
                }
                root.join(&variant.ok_or("Missing CUDA variant")?.directory)
                    .join(name)
            }
            "cuda-runtime" => root
                .join(&variant.ok_or("Missing CUDA variant")?.directory)
                .join(name),
            _ => {
                if base.is_file() {
                    if cfg!(windows) && hash(&base)? != hash(&source)? {
                        return Err(format!("Provider component ABI mismatch: {name}"));
                    }
                    continue;
                }
                if name.starts_with("llama-")
                    || name.starts_with("libllama")
                    || name.starts_with("libmtmd")
                    || name.starts_with("mtmd")
                    || name.contains("ggml-rpc")
                {
                    continue;
                }
                base
            }
        };
        private_dir(target.parent().ok_or("Invalid acceleration destination")?)?;
        if target.exists() {
            if hash(&target)? != hash(&source)? {
                return Err(format!("Conflicting acceleration dependency: {name}"));
            }
        } else {
            fs::copy(source, target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

type Stamp = Vec<(String, u64, SystemTime)>;
static VERIFIED: OnceLock<Mutex<BTreeMap<PathBuf, Stamp>>> = OnceLock::new();
fn validate_runtime(root: &Path, key: &str, base: &Value) -> Result<(), String> {
    validate_runtime_cancelled(root, key, base, &AtomicBool::new(false))
}
fn validate_runtime_cancelled(
    root: &Path,
    key: &str,
    base: &Value,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Acceleration runtime must be an ordinary directory".into());
    }
    let manifest = read_manifest(root)?;
    if manifest["commit"] != base["commit"]
        || manifest["recipeVersion"] != base["recipeVersion"]
        || manifest["features"] != base["features"]
        || manifest["vulkanPolicy"] != base["vulkanPolicy"]
        || manifest["platform"] != base["platform"]
        || manifest["arch"] != base["arch"]
        || manifest["hStudioAcceleration"]["baseKey"] != key
    {
        return Err("Acceleration cache does not match this provider build".into());
    }
    let files = manifest["files"]
        .as_object()
        .filter(|f| !f.is_empty() && f.len() <= 1024)
        .ok_or("Invalid acceleration inventory")?;
    if !files.contains_key(executable()) {
        return Err("Acceleration cache has no provider executable".into());
    }
    if base["files"].as_object().is_none_or(|baseline| {
        baseline
            .iter()
            .any(|(name, expected)| files.get(name) != Some(expected))
    }) {
        return Err("Acceleration cache changed the bundled provider core".into());
    }
    let mut stamp = vec![];
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .max_depth(12)
    {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err("Acceleration cache cannot contain symbolic links".into());
        }
        let name = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("Invalid acceleration file")?
            .replace('\\', "/");
        if name == ".gitkeep" {
            continue;
        }
        archive::safe_relative(&name)?;
        if name != "runtime-manifest.json" && !files.contains_key(&name) {
            return Err("Acceleration cache contains an unverified file".into());
        }
        let metadata = regular_file(entry.path())?;
        stamp.push((
            name,
            metadata.len(),
            metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        ));
    }
    if stamp.len() != files.len() + 1 {
        return Err("Acceleration cache has missing files".into());
    }
    stamp.sort_by(|a, b| a.0.cmp(&b.0));
    let verified = VERIFIED.get_or_init(Default::default);
    if verified
        .lock()
        .map_err(|_| "Acceleration verification unavailable")?
        .get(root)
        .is_some_and(|saved| saved == &stamp)
    {
        return Ok(());
    }
    let actual = inventory_cancelled(root, cancel)?;
    if actual.len() != files.len()
        || files
            .iter()
            .any(|(name, expected)| expected.as_str() != actual.get(name).map(String::as_str))
    {
        return Err("Acceleration cache integrity verification failed".into());
    }
    verified
        .lock()
        .map_err(|_| "Acceleration verification unavailable")?
        .insert(root.to_owned(), stamp);
    Ok(())
}
pub(crate) fn cached_resources(data_dir: &Path, resources: &Path) -> Option<PathBuf> {
    let (_, manifest, key) = baseline(resources).ok()?;
    let root = data_dir.join("acceleration").join(&key);
    for directory in [
        data_dir.join("acceleration"),
        root.clone(),
        root.join("generations"),
    ] {
        let metadata = fs::symlink_metadata(directory).ok()?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return None;
        }
    }
    let pointer = root.join("current.json");
    if regular_file(&pointer).ok()?.len() > 4096 {
        return None;
    }
    let pointer: Value = serde_json::from_slice(&fs::read(pointer).ok()?).ok()?;
    if pointer["baseKey"] != key {
        return None;
    }
    let generation = pointer["generation"].as_str()?;
    uuid::Uuid::parse_str(generation).ok()?;
    let stage = root.join("generations").join(generation);
    if fs::symlink_metadata(&stage).ok()?.file_type().is_symlink() {
        return None;
    }
    validate_runtime(&stage.join("runtimes"), &key, &manifest).ok()?;
    Some(stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (PathBuf, PathBuf, Value, String) {
        let root = std::env::temp_dir().join(format!(
            "hstudio-acceleration-cache-{}",
            uuid::Uuid::new_v4()
        ));
        let resources = root.join("resources");
        private_dir(&resources.join("runtimes")).unwrap();
        fs::write(
            resources.join("runtimes").join(executable()),
            b"trusted core",
        )
        .unwrap();
        let manifest = json!({"commit":asset_lock().unwrap().commit,"recipeVersion":4,"platform":"fixture","arch":"fixture","backend":"dynamic","version":"probe output path A","backends":["cpu","vulkan"],"files":inventory(&resources.join("runtimes")).unwrap()});
        fs::write(
            resources.join("runtimes/runtime-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let (_, base, key) = baseline(&resources).unwrap();
        (root, resources, base, key)
    }
    fn publish_fixture(root: &Path, base: &Value, key: &str) -> PathBuf {
        let generation = uuid::Uuid::new_v4().to_string();
        let directory = root
            .join("acceleration")
            .join(key)
            .join("generations")
            .join(&generation);
        let runtime = directory.join("runtimes");
        private_dir(&runtime).unwrap();
        fs::write(runtime.join(executable()), b"trusted core").unwrap();
        fs::write(runtime.join("component.dll"), b"component").unwrap();
        let mut manifest = base.clone();
        manifest["files"] = json!(inventory(&runtime).unwrap());
        manifest["hStudioAcceleration"] = json!({"baseKey":key,"candidate":"fixture"});
        fs::write(
            runtime.join("runtime-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("acceleration").join(key).join("current.json"),
            serde_json::to_vec(&json!({"baseKey":key,"generation":generation})).unwrap(),
        )
        .unwrap();
        directory
    }
    #[test]
    fn expanded_cache_preserves_native_policy_features_and_recipe() {
        let (root, _resources, mut base, key) = fixture();
        base["features"] = json!({"vulkanMemoryPolicy":"auto-on-off-v1"});
        base["vulkanPolicy"] = json!({"feature":"auto-on-off-v1","engineCommit":base["commit"]});
        let directory = publish_fixture(&root, &base, &key).join("runtimes");
        assert!(validate_runtime(&directory,&key,&base).is_ok());
        for field in ["features","vulkanPolicy","recipeVersion"] {
            let mut changed = read_manifest(&directory).unwrap();
            changed[field] = Value::Null;
            fs::write(directory.join("runtime-manifest.json"),serde_json::to_vec(&changed).unwrap()).unwrap();
            assert!(validate_runtime(&directory,&key,&base).unwrap_err().contains("does not match"));
            changed[field] = base[field].clone();
            fs::write(directory.join("runtime-manifest.json"),serde_json::to_vec(&changed).unwrap()).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_key_ignores_probe_paths_but_invalidates_changed_core() {
        let (root, resources, mut base, key) = fixture();
        let directory = publish_fixture(&root, &base, &key);
        assert_eq!(cached_resources(&root, &resources), Some(directory.clone()));
        base["version"] = json!("different temporary probe directory");
        fs::write(
            resources.join("runtimes/runtime-manifest.json"),
            serde_json::to_vec(&base).unwrap(),
        )
        .unwrap();
        assert_eq!(baseline(&resources).unwrap().2, key);
        assert_eq!(cached_resources(&root, &resources), Some(directory));
        base["files"][executable()] = json!("0".repeat(64));
        fs::write(
            resources.join("runtimes/runtime-manifest.json"),
            serde_json::to_vec(&base).unwrap(),
        )
        .unwrap();
        assert!(cached_resources(&root, &resources).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn metadata_cache_still_rejects_extra_libraries_tampering_and_unsafe_pointers() {
        let (root, resources, base, key) = fixture();
        let directory = publish_fixture(&root, &base, &key);
        assert!(cached_resources(&root, &resources).is_some());
        fs::write(directory.join("runtimes/extra.dll"), b"unverified").unwrap();
        assert!(cached_resources(&root, &resources).is_none());
        fs::remove_file(directory.join("runtimes/extra.dll")).unwrap();
        assert!(cached_resources(&root, &resources).is_some());
        fs::write(directory.join("runtimes/component.dll"), b"modified").unwrap();
        assert!(cached_resources(&root, &resources).is_none());
        fs::write(
            root.join("acceleration").join(&key).join("current.json"),
            serde_json::to_vec(&json!({"baseKey":key,"generation":"../../outside"})).unwrap(),
        )
        .unwrap();
        assert!(cached_resources(&root, &resources).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn incomplete_cleanup_keeps_published_and_previous_generations() {
        let (root, _, _, key) = fixture();
        let generations = root.join("acceleration").join(key).join("generations");
        private_dir(&generations).unwrap();
        let published = generations.join(uuid::Uuid::new_v4().to_string());
        private_dir(&published).unwrap();
        private_dir(&generations.join(".stage-abandoned")).unwrap();
        private_dir(&root.join("acceleration/downloads")).unwrap();
        fs::write(
            root.join("acceleration/downloads/abandoned.part"),
            b"partial",
        )
        .unwrap();
        cleanup_incomplete(&root.join("acceleration"), &generations).unwrap();
        assert!(published.exists());
        assert!(!generations.join(".stage-abandoned").exists());
        assert!(!root.join("acceleration/downloads/abandoned.part").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cuda_variant_needs_the_driver_and_entire_gpu_group() {
        use crate::cuda_compat::{CudaCompatibility, CudaDeviceCompatibility};
        let lock = asset_lock().unwrap();
        let mut hardware = CudaCompatibility {
            driver_version: 13040,
            devices: vec![CudaDeviceCompatibility {
                name: "NVIDIA".into(),
                compute_major: 8,
                compute_minor: 9,
            }],
        };
        let plan = cuda_plan(&lock, &hardware).unwrap().unwrap();
        assert_eq!(plan.variant.unwrap().version, "13.4");
        hardware.devices[0].compute_major = 6;
        hardware.devices[0].compute_minor = 1;
        let plan = cuda_plan(&lock, &hardware).unwrap().unwrap();
        assert!(plan.variant.unwrap().version.starts_with("12."));
        hardware.devices.push(CudaDeviceCompatibility {
            name: "new NVIDIA".into(),
            compute_major: 12,
            compute_minor: 0,
        });
        // Linux CUDA 12.8 supports both generations; the Windows 12.4
        // package does not support the newer device in this mixed group.
        assert_eq!(
            cuda_plan(&lock, &hardware).unwrap().is_some(),
            !cfg!(windows)
        );
        hardware.devices[0].compute_major = 4;
        assert!(cuda_plan(&lock, &hardware).unwrap().is_none());
        hardware.devices.clear();
        assert!(cuda_plan(&lock, &hardware).unwrap().is_none());
    }
    #[test]
    fn backend_reports_require_real_device_records() {
        assert!(output_has_backend(
            "Available devices:\n  CUDA0: NVIDIA (8000 MiB, 7000 MiB free)",
            "cuda"
        ));
        assert!(!output_has_backend(
            "ggml_cuda: device count 2\nAvailable devices:\n  (none)",
            "cuda"
        ));
        assert!(!output_has_backend(
            "Available devices:\n  CUDAwarning: driver message",
            "cuda"
        ));
    }
    #[tokio::test]
    async fn idle_close_is_nonblocking_and_network_waits_are_cancellable() {
        let manager = AccelerationManager::default();
        assert!(!manager.is_active());
        manager.prepare_close().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let before = Instant::now();
        let result = cancellable(std::future::pending::<()>(), &cancel).await;
        assert!(result.is_err());
        assert!(before.elapsed() < Duration::from_secs(1));
    }
}
