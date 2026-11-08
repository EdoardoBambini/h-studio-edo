//! Isolated, bounded verification of the actual packaged inference engine.
//! A deterministic 40 KiB synthetic GGUF exercises initialization, GPU buffers,
//! prompt evaluation and decoding. No user's model, provider or catalog is used.
use crate::settings::Settings;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(super) struct VerifiedDevice { pub pci_bus_id: Option<String>, pub error: Option<String> }
type Verification = Result<VerifiedDevice, String>;
type Cache = HashMap<String, (Instant, Verification)>;

/// Serialize tiny device checks and retain results in this owner process. A
/// hot catalog edit never runs this path; changed runtime files invalidate it.
pub(super) fn verify(binary: &Path, device: &str, settings: &Settings, cancel: Option<&AtomicBool>, deadline: Instant) -> Verification {
    cancelled(cancel)?;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let key = cache_key(binary, device, settings)?;
    let shared = CACHE.get_or_init(Default::default);
    let mut cache = loop {
        cancelled(cancel)?;
        if Instant::now() >= deadline { return Err("GPU verification is deferred until the next check".into()); }
        match shared.try_lock() {
            Ok(cache) => break cache,
            Err(std::sync::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(25)),
            Err(_) => return Err("Device verification state unavailable".into()),
        }
    };
    if let Some((when, result)) = cache.get(&key) {
        let ttl = if result.as_ref().is_ok_and(|device|device.error.is_none()) { Duration::from_secs(300) } else { Duration::from_secs(15) };
        if when.elapsed() < ttl { return result.clone(); }
    }
    cancelled(cancel)?;
    let result = run(binary, device, settings, cancel, deadline);
    if !cancel.is_some_and(|flag|flag.load(Ordering::Relaxed)) {
        if cache.len() >= 64 { cache.clear(); }
        cache.insert(key, (Instant::now(), result.clone()));
    }
    result
}

fn cache_key(binary: &Path, device: &str, settings: &Settings) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(binary.to_string_lossy().as_bytes());
    hash.update(device.as_bytes());
    hash.update(settings.vulkan_memory_workaround.as_str().as_bytes());
    hash.update([u8::from(settings.cuda_larger_launch_queues)]);
    let directory = binary.parent().ok_or("Runtime directory unavailable")?;
    if let Ok(manifest) = fs::read(directory.join("runtime-manifest.json")) { hash.update(manifest); }
    let mut files = vec![binary.to_path_buf()];
    for entry in fs::read_dir(directory).map_err(|_| "Cannot inspect runtime files")?.flatten() {
        let path = entry.path();
        if path.is_file() { files.push(path); }
        // Acceleration variants are one level below the verified core.
        else if entry.file_name() == "cuda" {
            for variant in fs::read_dir(path).into_iter().flatten().flatten() {
                files.extend(fs::read_dir(variant.path()).into_iter().flatten().flatten().map(|entry|entry.path()).filter(|path|path.is_file()));
            }
        }
    }
    files.sort();
    for file in files {
        let metadata = fs::metadata(&file).map_err(|_| "Cannot inspect runtime file")?;
        hash.update(file.to_string_lossy().as_bytes());
        hash.update(metadata.len().to_le_bytes());
        if let Ok(modified) = metadata.modified().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)) {
            hash.update(modified.as_nanos().to_le_bytes());
        }
    }
    // Visibility is intentionally inherited by llama.cpp, so it affects which
    // physical device a runtime ordinal denotes.
    for name in ["CUDA_VISIBLE_DEVICES", "HIP_VISIBLE_DEVICES", "ROCR_VISIBLE_DEVICES", "GGML_VK_VISIBLE_DEVICES", "ONEAPI_DEVICE_SELECTOR"] {
        hash.update(name); hash.update(std::env::var(name).unwrap_or_default());
    }
    for gpu in crate::gpu_memory::sample() {
        hash.update(gpu.id); hash.update(gpu.name);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Busy/full devices, interrupted checks and startup timeouts do not establish
/// incompatibility. Only concrete unsupported kernels or incorrect numerical
/// results exclude a device from Auto. Candidate installation still requires
/// a completed positive verification before publishing a module.
pub(super) fn conclusively_incompatible(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    ["invalid numerical results", "no kernel image is available", "invalid device function", "unsupported gpu architecture", "not compiled for this gpu", "did not offload the synthetic workload"].iter().any(|reason|error.contains(reason))
}

fn cancelled(cancel: Option<&AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag|flag.load(Ordering::Relaxed)) { Err("Acceleration setup cancelled".into()) } else { Ok(()) }
}

struct ProbeDirectory(PathBuf);
impl ProbeDirectory {
    fn create() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("hstudio-device-probe-{}", uuid::Uuid::new_v4()));
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|_| "Cannot create isolated device check")?;
        Ok(Self(path))
    }
}
impl Drop for ProbeDirectory { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
struct ProbeChild(Child);
impl Drop for ProbeChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match self.0.try_wait() { Ok(Some(_)) | Err(_) => return, Ok(None) => thread::sleep(Duration::from_millis(10)) }
        }
        // Do not block the GUI indefinitely if the graphics driver is wedged.
        #[cfg(unix)] {
            let pid = self.0.id() as libc::pid_t;
            thread::spawn(move || unsafe { libc::waitpid(pid,std::ptr::null_mut(),0); });
        }
    }
}

fn collect(stream: impl Read + Send + 'static, log: Arc<Mutex<String>>) {
    thread::spawn(move || {
        let mut stream = stream;
        let mut bytes = [0u8; 4096];
        while let Ok(count) = stream.read(&mut bytes) {
            if count == 0 { break; }
            if let Ok(mut output) = log.lock() {
                // Keep the first diagnostics: device identity/offload records
                // precede HTTP logs. Continue draining after reaching the cap.
                if output.len() < 128 * 1024 { output.push_str(&String::from_utf8_lossy(&bytes[..count])); }
            }
        }
    });
}

#[derive(Default)]
struct ProbeLogs { stdout: Arc<Mutex<String>>, stderr: Arc<Mutex<String>> }
impl ProbeLogs {
    fn snapshot(&self) -> String {
        // Preserve each stream's line boundaries. A router-state JSON record
        // on stdout must not splice into a device identity logged on stderr.
        format!("{}\n{}",self.stdout.lock().map(|s|s.clone()).unwrap_or_default(),self.stderr.lock().map(|s|s.clone()).unwrap_or_default())
    }
}

fn run(binary: &Path, device: &str, settings: &Settings, cancel: Option<&AtomicBool>, overall_deadline: Instant) -> Verification {
    let directory = ProbeDirectory::create()?;
    let model = directory.0.join("synthetic.gguf");
    fs::write(&model, synthetic_gguf()).map_err(|_| "Cannot prepare isolated device check")?;
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|_| "No local port is available for device verification")?;
    let address = listener.local_addr().map_err(|_| "Cannot reserve a local device-check port")?;
    let key = uuid::Uuid::new_v4().simple().to_string();
    let mut command = Command::new(binary);
    command.args(["--model"]).arg(&model)
        .args(["--device", device, "--n-gpu-layers", "999", "--ctx-size", "256", "--batch-size", "8", "--ubatch-size", "8", "--parallel", "1", "--host", "127.0.0.1", "--port", &address.port().to_string(), "--api-key", &key, "--flash-attn", "off", "--fit", "off", "--threads", "1", "--threads-batch", "1", "--threads-http", "1", "--cache-ram", "0", "--log-verbosity", "4"])
        // The pinned server's managed-instance protocol monitors stdin EOF.
        // The value is only a presence marker, not a router to contact. Keeping
        // the write end in this Child binds an initialized probe to its owner
        // even if the app crashes, on macOS, Linux and Windows alike.
        .env("LLAMA_SERVER_ROUTER_PORT","0").env("LLAMA_SERVER_CHILD_ROLE","instance")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    super::configure_environment(&mut command, binary, settings)?;
    #[cfg(target_os="linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent=std::process::id() as libc::pid_t;
        unsafe { command.pre_exec(move|| {
            // Only async-signal-safe syscalls are used between fork and exec.
            // Also cover parent death before the child installed its signal.
            if libc::prctl(libc::PR_SET_PDEATHSIG,libc::SIGKILL)!=0 { return Err(std::io::Error::last_os_error()); }
            if libc::getppid()!=parent { return Err(std::io::Error::from_raw_os_error(libc::ECHILD)); }
            Ok(())
        }); }
    }
    #[cfg(windows)] { use std::os::windows::process::CommandExt; command.creation_flags(0x0800_0000); }
    drop(listener);
    let mut child = ProbeChild(command.spawn().map_err(|_| "Cannot start isolated GPU verification")?);
    let logs = ProbeLogs::default();
    collect(child.0.stdout.take().unwrap(), logs.stdout.clone());
    collect(child.0.stderr.take().unwrap(), logs.stderr.clone());
    let budget = super::device_probe_budget(Duration::from_secs(if device.starts_with("MTL") { 90 } else { 20 }));
    let deadline = (Instant::now() + budget).min(overall_deadline);
    let result = (|| -> Result<(), String> {
    loop {
        cancelled(cancel)?;
        if child.0.try_wait().map_err(|_| "Cannot check the verification process")?.is_some() { return Err(failure(&logs, "The GPU could not initialize")); }
        if Instant::now() >= deadline { return Err("GPU workload verification timed out. Check the graphics driver and retry.".into()); }
        if http(address, "GET", "/health", "", &key, deadline, cancel).is_ok_and(|(status,_)|status == 200) { break; }
        thread::sleep(Duration::from_millis(30));
    }
    let request = r#"{"prompt":[1,4,5,6],"n_predict":2,"temperature":0,"n_probs":4,"return_tokens":true,"cache_prompt":false,"ignore_eos":true}"#;
    let (status, body) = http(address, "POST", "/completion", request, &key, deadline, cancel)?;
    if status != 200 { return Err(failure(&logs, "The GPU workload did not complete")); }
    let response: serde_json::Value = serde_json::from_slice(&body).map_err(|_| "Invalid response from GPU verification")?;
    validate_response(&response)?;
    let captured = logs.snapshot();
    // Requiring both actual offload and selected-device initialization prevents
    // a silently successful CPU fallback from validating a broken GPU module.
    parse_device_identity(&captured, device)?;
    if !captured.contains("offloaded 2/2 layers to GPU") { return Err("The runtime did not offload the synthetic workload to the selected GPU".into()); }
    Ok(())
    })();
    // A load can run out of memory after the engine has already identified
    // the selected physical GPU. Preserve that identity for busy devices.
    let captured = logs.snapshot();
    let pci_bus_id = parse_device_identity(&captured,device).ok().flatten();
    Ok(VerifiedDevice { pci_bus_id, error: result.err() })
}

fn failure(logs: &ProbeLogs, message: &str) -> String {
    let text = logs.snapshot();
    let reason = text.lines().rev().find(|line| line.to_ascii_lowercase().contains("error") || line.contains("failed")).unwrap_or("");
    if reason.is_empty() { message.into() } else { format!("{message}: {}", reason.chars().take(500).collect::<String>()) }
}

fn validate_response(response: &serde_json::Value) -> Result<(), String> {
    if response["tokens_predicted"].as_u64() != Some(2) || response["tokens_evaluated"].as_u64() != Some(4) { return Err("The GPU did not complete prompt evaluation and decoding".into()); }
    let probabilities = response["completion_probabilities"].as_array().filter(|values|values.len() == 2).ok_or("GPU verification did not return token probabilities")?;
    for (index,value) in probabilities.iter().enumerate() {
        if !value["logprob"].as_f64().is_some_and(|v|v.is_finite() && (-10.0..=0.0).contains(&v)) || value["id"].as_u64().is_none_or(|id| id >= 32) { return Err("GPU verification returned invalid numerical results".into()); }
        // CPU and Metal agree within 2e-6 for this pinned F32 fixture. Leave
        // ample room for legitimate kernel precision differences, while still
        // rejecting uniform/zero/corrupt logits instead of only checking JSON.
        let expected = [-3.2736871242523193,-3.2704598903656006][index];
        if (value["logprob"].as_f64().unwrap()-expected).abs() > 0.02 || index == 0 && value["id"].as_u64() != Some(16) {
            return Err("GPU verification returned invalid numerical results".into());
        }
    }
    Ok(())
}

fn parse_device_identity(logs: &str, device: &str) -> Result<Option<String>, String> {
    let prefix = format!("using device {device} (");
    let identities = logs.lines().filter_map(|line|line.split_once(&prefix).map(|(_,record)|record)).filter_map(|record|record.rsplit_once(") (").map(|(_,id)|id)).filter_map(|record|record.split_once(") - ").map(|(id,_)|id)).collect::<Vec<_>>();
    if identities.len() != 1 { return Err("The runtime did not confirm initialization of the selected GPU".into()); }
    let id = identities[0].to_ascii_lowercase();
    let bytes = id.as_bytes();
    let pci = bytes.len() == 12 && bytes[4] == b':' && bytes[7] == b':' && bytes[10] == b'.'
        && [0..4,5..7,8..10,11..12].into_iter().all(|range|bytes[range].iter().all(u8::is_ascii_hexdigit)) && matches!(bytes[11],b'0'..=b'7');
    Ok(pci.then_some(id))
}

fn http(address: std::net::SocketAddr, method: &str, path: &str, body: &str, key: &str, deadline: Instant, cancel: Option<&AtomicBool>) -> Result<(u16, Vec<u8>), String> {
    cancelled(cancel)?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(100)).map_err(|_| "Device check is starting")?;
    stream.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e|e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_millis(200))).map_err(|e|e.to_string())?;
    write!(stream,"{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).map_err(|_| "Cannot communicate with isolated device check")?;
    let mut bytes = Vec::new(); let mut buffer = [0u8;4096];
    while Instant::now() < deadline {
        cancelled(cancel)?;
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => { bytes.extend_from_slice(&buffer[..count]); if bytes.len()>256*1024 { return Err("Device check response exceeds its limit".into()); } },
            Err(error) if matches!(error.kind(),std::io::ErrorKind::WouldBlock|std::io::ErrorKind::TimedOut) => continue,
            Err(_) => return Err("Device check connection was interrupted".into()),
        }
    }
    let split = bytes.windows(4).position(|window|window == b"\r\n\r\n").ok_or("Incomplete device check response")?;
    let header = std::str::from_utf8(&bytes[..split]).map_err(|_| "Invalid device check response")?;
    let status = header.lines().next().and_then(|line|line.split_whitespace().nth(1)).and_then(|s|s.parse::<u16>().ok()).ok_or("Invalid device check status")?;
    Ok((status,bytes[split+4..].to_vec()))
}

fn synthetic_gguf() -> Vec<u8> {
    fn string(out: &mut Vec<u8>, value: &str) { out.extend_from_slice(&(value.len() as u64).to_le_bytes()); out.extend_from_slice(value.as_bytes()); }
    fn entry(out: &mut Vec<u8>, key: &str, kind: u32, value: &[u8]) { string(out,key);out.extend_from_slice(&kind.to_le_bytes());out.extend_from_slice(value); }
    let mut metadata = Vec::new();
    let mut architecture = Vec::new();string(&mut architecture,"llama");entry(&mut metadata,"general.architecture",8,&architecture);
    let mut name = Vec::new();string(&mut name,"hStudio synthetic device probe");entry(&mut metadata,"general.name",8,&name);
    for (key,value) in [("context_length",256u32),("embedding_length",32),("block_count",1),("feed_forward_length",32),("attention.head_count",1),("attention.head_count_kv",1),("rope.dimension_count",32)] { entry(&mut metadata,&format!("llama.{key}"),4,&value.to_le_bytes()); }
    entry(&mut metadata,"llama.attention.layer_norm_rms_epsilon",6,&0.00001f32.to_le_bytes());
    let mut tokenizer = Vec::new();string(&mut tokenizer,"llama");entry(&mut metadata,"tokenizer.ggml.model",8,&tokenizer);
    let mut tokens = Vec::new(); tokens.extend_from_slice(&8u32.to_le_bytes());tokens.extend_from_slice(&32u64.to_le_bytes());
    for token in ["<unk>".into(),"<s>".into(),"</s>".into()].into_iter().chain((0u8..29).map(|i|char::from(b'A'+i).to_string())) { string(&mut tokens,&token); }
    entry(&mut metadata,"tokenizer.ggml.tokens",9,&tokens);
    let mut scores = Vec::new();scores.extend_from_slice(&6u32.to_le_bytes());scores.extend_from_slice(&32u64.to_le_bytes());scores.extend_from_slice(&[0;128]);entry(&mut metadata,"tokenizer.ggml.scores",9,&scores);
    let mut kinds = Vec::new();kinds.extend_from_slice(&5u32.to_le_bytes());kinds.extend_from_slice(&32u64.to_le_bytes());for i in 0..32 { kinds.extend_from_slice(&(if i==0 {2i32} else if i<3 {3} else {1}).to_le_bytes()); }entry(&mut metadata,"tokenizer.ggml.token_type",9,&kinds);
    for (key,value) in [("bos_token_id",1u32),("eos_token_id",2),("unknown_token_id",0)] { entry(&mut metadata,&format!("tokenizer.ggml.{key}"),4,&value.to_le_bytes()); }
    let tensors = [("token_embd.weight",2),("output_norm.weight",1),("output.weight",2),("blk.0.attn_norm.weight",1),("blk.0.attn_q.weight",2),("blk.0.attn_k.weight",2),("blk.0.attn_v.weight",2),("blk.0.attn_output.weight",2),("blk.0.ffn_norm.weight",1),("blk.0.ffn_gate.weight",2),("blk.0.ffn_down.weight",2),("blk.0.ffn_up.weight",2)];
    let mut info = Vec::new();let mut data = Vec::new();
    for (name, dimensions) in tensors {
        string(&mut info,name);info.extend_from_slice(&(dimensions as u32).to_le_bytes());for _ in 0..dimensions { info.extend_from_slice(&32u64.to_le_bytes()); }info.extend_from_slice(&0u32.to_le_bytes());info.extend_from_slice(&(data.len() as u64).to_le_bytes());
        for i in 0..if dimensions == 1 {32} else {1024} { let value = if dimensions == 1 {1.0f32} else {(0.01*(i as f64*0.7+name.len() as f64).sin()) as f32};data.extend_from_slice(&value.to_le_bytes()); }
    }
    let mut output = b"GGUF".to_vec();output.extend_from_slice(&3u32.to_le_bytes());output.extend_from_slice(&12u64.to_le_bytes());output.extend_from_slice(&17u64.to_le_bytes());output.extend(metadata);output.extend(info);output.resize(output.len().div_ceil(32)*32,0);output.extend(data);output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_is_tiny_deterministic_and_has_no_user_data() {
        let data=synthetic_gguf();assert_eq!(data,synthetic_gguf());assert!(data.len()<48*1024);assert_eq!(&data[..4],b"GGUF");
        let directory=ProbeDirectory::create().unwrap();let path=directory.0.join("probe.gguf");fs::write(&path,data).unwrap();
        assert!(crate::gguf::read(&path).is_ok());
    }
    #[test]
    fn only_the_requested_device_can_establish_hardware_identity() {
        let logs="llama: using device Vulkan0 (AMD Radeon (RADV)) (0000:C1:00.0) - 123 MiB free\nllama: offloaded 2/2 layers to GPU";
        assert_eq!(parse_device_identity(logs,"Vulkan0").unwrap().as_deref(),Some("0000:c1:00.0"));
        assert!(parse_device_identity(logs,"Vulkan1").is_err());
        assert_eq!(parse_device_identity("llama: using device MTL0 (Apple M1 Max) (unknown id) - 100 MiB free","MTL0").unwrap(),None);
    }
    #[test]
    fn missing_or_nonfinite_results_do_not_validate_a_device() {
        assert!(validate_response(&serde_json::json!({"tokens_predicted":2,"tokens_evaluated":4,"completion_probabilities":[{"id":2,"logprob":null},{"id":2,"logprob":-3.0}]})).is_err());
        assert!(validate_response(&serde_json::json!({"tokens_predicted":1})).is_err());
        assert!(validate_response(&serde_json::json!({"tokens_predicted":2,"tokens_evaluated":4,"completion_probabilities":[{"id":16,"logprob":-3.273687},{"id":26,"logprob":-3.27046}]})).is_ok());
        assert!(validate_response(&serde_json::json!({"tokens_predicted":2,"tokens_evaluated":4,"completion_probabilities":[{"id":16,"logprob":-3.4657359},{"id":26,"logprob":-3.4657359}]})).is_err());
        for temporary in ["out of memory", "GPU workload verification timed out", "device is busy", "Cannot reserve a local port"] { assert!(!conclusively_incompatible(temporary)); }
        assert!(conclusively_incompatible("CUDA: no kernel image is available"));
    }
    #[test]
    fn cancellation_precedes_filesystem_or_gpu_initialization() {
        let cancel=AtomicBool::new(true);
        let error=verify(Path::new("/nonexistent/runtime"),"Vulkan0",&Settings::default(),Some(&cancel),Instant::now()+Duration::from_secs(60)).unwrap_err();
        assert_eq!(error,"Acceleration setup cancelled");
    }
    #[test]
    #[cfg(unix)]
    fn interrupted_workload_reaps_process_and_removes_its_synthetic_model() {
        use std::os::unix::fs::PermissionsExt;
        let root=ProbeDirectory::create().unwrap();let binary=root.0.join("fake-runtime");let pid_file=root.0.join("pid");let model_file=root.0.join("model-path");
        let quote=|path:&Path|format!("'{}'",path.to_string_lossy().replace('\'',"'\\''"));
        fs::write(&binary,format!("#!/bin/sh\nprintf '%s\\n' \"$$\" >{}\nprintf '%s\\n' \"$2\" >{}\nexec /bin/sleep 30\n",quote(&pid_file),quote(&model_file))).unwrap();
        fs::set_permissions(&binary,fs::Permissions::from_mode(0o700)).unwrap();
        let flag=Arc::new(AtomicBool::new(false));let cancel=flag.clone();
        let ready_pid=pid_file.clone();let ready_model=model_file.clone();
        let stop=thread::spawn(move||{
            let deadline=Instant::now()+Duration::from_secs(10);
            while Instant::now()<deadline {
                if fs::metadata(&ready_pid).is_ok_and(|m|m.len()>0) && fs::metadata(&ready_model).is_ok_and(|m|m.len()>0) {
                    let at=Instant::now();cancel.store(true,Ordering::Relaxed);return Some(at);
                }
                thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true,Ordering::Relaxed);None
        });
        let result=run(&binary,"Vulkan0",&Settings::default(),Some(&flag),Instant::now()+Duration::from_secs(90)).unwrap();
        let cancelled_at=stop.join().unwrap().expect("The fake runtime must confirm process/model startup before cancellation");
        assert_eq!(result.error.as_deref(),Some("Acceleration setup cancelled"));assert!(cancelled_at.elapsed()<Duration::from_secs(3));
        let pid=fs::read_to_string(pid_file).unwrap().trim().parse::<i32>().unwrap();assert_eq!(unsafe{libc::kill(pid,0)},-1);
        let model=PathBuf::from(fs::read_to_string(model_file).unwrap().trim());assert!(!model.exists());assert!(!model.parent().unwrap().exists());
    }
    #[test]
    #[ignore="Uses the packaged local runtime, no user model or provider"]
    fn real_tiny_gpu_workload() {
        let binary=Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/runtimes").join(if cfg!(windows){"llama-server.exe"}else{"llama-server"});
        let device=std::env::var("H_STUDIO_TEST_GPU").unwrap_or_else(|_|"MTL0".into());
        let result=run(&binary,&device,&Settings::default(),None,Instant::now()+Duration::from_secs(90)).unwrap();assert!(result.error.is_none(),"{result:?}");
        eprintln!("Verified {device} with the packaged engine: {result:?}");
    }
}
