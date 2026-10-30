//! Select a self-contained CPU build when the bundled Vulkan build cannot run.
//! Probing enumerates devices only; it never opens a model or adopts a provider.
use crate::settings::Settings;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Selection {
    pub binary: PathBuf,
    pub warning: Option<String>,
}

pub(crate) fn select(primary: PathBuf, settings: &Settings) -> Result<Selection, String> {
    // User overrides are intentional, and are never replaced by an app binary.
    if !settings.runner_path.is_empty() {
        return Ok(Selection {
            binary: primary,
            warning: None,
        });
    }
    let Some(directory) = primary.parent() else {
        return Ok(Selection {
            binary: primary,
            warning: None,
        });
    };
    let manifest = directory.join("runtime-manifest.json");
    let value: serde_json::Value = match fs::read(manifest) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid bundled runtime manifest: {e}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Selection {
                binary: primary,
                warning: None,
            });
        }
        Err(error) => return Err(format!("Cannot read bundled runtime manifest: {error}")),
    };
    if value["backend"] != "vulkan" {
        return Ok(Selection {
            binary: primary,
            warning: None,
        });
    }
    let fallback_name = if cfg!(windows) {
        "cpu/llama-server.exe"
    } else {
        "cpu/llama-server"
    };
    let fallback = directory.join(fallback_name);
    if value["fallback"]["backend"] != "cpu"
        || value["fallback"]["executable"] != fallback_name
        || !fallback.is_file()
    {
        return Err("The bundled Vulkan runtime is missing its CPU fallback. Rebuild the source runtime or reinstall the app.".into());
    }
    #[cfg(windows)]
    suppress_runtime_error_dialogs();
    let (status, output) = probe(&primary, settings)?;
    let reason = fallback_reason(status, &output)?;
    let Some(reason) = reason else {
        return Ok(Selection {
            binary: primary,
            warning: None,
        });
    };
    // Verify the fallback itself starts; never hide an unrelated damaged install.
    let (cpu_status, cpu_output) = probe(&fallback, settings)?;
    if !cpu_status.success() || !cpu_output.contains("Available devices:") {
        return Err(format!(
            "{reason}. The bundled CPU runtime also failed: {}",
            diagnostic(cpu_status, &cpu_output)
        ));
    }
    Ok(Selection {
        binary: fallback,
        warning: Some(format!("{reason}. Using the bundled CPU runtime; inference may be slower. GPU acceleration requires a compatible GPU and graphics driver.")),
    })
}

fn fallback_reason(status: ExitStatus, output: &str) -> Result<Option<&'static str>, String> {
    if status.success() {
        let Some((_, devices)) = output.split_once("Available devices:") else {
            return Err(format!(
                "The bundled GPU runtime returned an unrecognized device report: {}",
                diagnostic(status, output)
            ));
        };
        if devices.lines().any(|line| {
            line.trim().split_once(':').is_some_and(|(name, _)| {
                name.strip_prefix("Vulkan").is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit())
                })
            })
        }) {
            return Ok(None);
        }
        if devices.lines().any(|line| line.trim() == "(none)") {
            return Ok(Some("No compatible Vulkan device was found"));
        }
        return Err(format!(
            "The bundled GPU runtime returned an unrecognized device report: {}",
            diagnostic(status, output)
        ));
    }
    // Windows reports this before main() when a required DLL is unavailable.
    // Linux's dynamic loader reports the exact missing Vulkan SONAME on stderr.
    if status.code().is_some_and(|code| code as u32 == 0xC000_0135)
        || (status.code() == Some(127)
            && output.contains("error while loading shared libraries:")
            && output.contains("libvulkan.so"))
    {
        return Ok(Some(
            "A dependency required by the Vulkan runtime is unavailable",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if status.signal() == Some(libc::SIGILL) {
            return Ok(Some(
                "The optimized runtime uses instructions unavailable on this CPU",
            ));
        }
    }
    if status.code().is_some_and(|code| code as u32 == 0xC000_001D) {
        return Ok(Some(
            "The optimized runtime uses instructions unavailable on this CPU",
        ));
    }
    Err(format!(
        "The bundled GPU runtime could not enumerate devices: {}",
        diagnostic(status, output)
    ))
}

fn diagnostic(status: ExitStatus, output: &str) -> String {
    let output: String = output.trim().chars().take(2000).collect();
    if output.is_empty() {
        status.to_string()
    } else {
        format!("{status}: {output}")
    }
}

#[cfg(windows)]
fn suppress_runtime_error_dialogs() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
    };
    static MODE: std::sync::Once = std::sync::Once::new();
    // The subprocess must inherit a process error mode, not just a thread's
    // mode. Keep it as a process policy instead of racing a temporary global
    // change with other concurrent spawns. Preserve all existing mode bits.
    // Runtime failures are reported through the provider's logs and errors.
    MODE.call_once(|| unsafe {
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    });
}

fn probe(binary: &Path, settings: &Settings) -> Result<(ExitStatus, String), String> {
    let mut command = Command::new(binary);
    command
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_environment(&mut command, binary, settings)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot check bundled runtime {}: {e}", binary.display()))?;
    // Read both streams concurrently so a verbose driver cannot deadlock startup.
    fn collect(stream: impl Read + Send + 'static) -> thread::JoinHandle<String> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.take(64 * 1024).read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    }
    let stdout = collect(child.stdout.take().unwrap());
    let stderr = collect(child.stderr.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(e) => format!("Cannot check bundled GPU runtime: {e}"),
                    _ => "The bundled runtime's device check timed out. Check the graphics driver and try again.".into(),
                });
            }
        }
    };
    let output = format!(
        "{}\n{}",
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default()
    );
    Ok((status, output))
}

pub(crate) fn configure_environment(
    command: &mut Command,
    binary: &Path,
    settings: &Settings,
) -> Result<(), String> {
    if settings.amd_vulkan_workaround {
        command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    }
    let Some(directory) = binary.parent() else {
        return Ok(());
    };
    #[cfg(target_os = "linux")]
    let (variable, mut paths) = (
        "LD_LIBRARY_PATH",
        vec![directory.to_path_buf(), directory.join("lib")],
    );
    #[cfg(target_os = "macos")]
    let (variable, mut paths) = (
        "DYLD_LIBRARY_PATH",
        vec![directory.to_path_buf(), directory.join("lib")],
    );
    #[cfg(windows)]
    let (variable, mut paths) = ("PATH", vec![directory.to_path_buf()]);
    paths.extend(std::env::split_paths(
        &std::env::var_os(variable).unwrap_or_default(),
    ));
    command.env(
        variable,
        std::env::join_paths(paths).map_err(|e| e.to_string())?,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    fn exit(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }
    #[cfg(windows)]
    fn exit(code: i32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code as u32)
    }
    #[test]
    fn device_report_preserves_acceleration_and_does_not_hide_unrelated_failures() {
        assert!(fallback_reason(
            exit(0),
            "Available devices:\n  Vulkan0: AMD Radeon (24000 MiB, 23000 MiB free)\n"
        )
        .unwrap()
        .is_none());
        assert!(fallback_reason(exit(0), "Available devices:\n  (none)\n")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0), "unexpected report").is_err());
        assert!(fallback_reason(exit(1), "invalid option").is_err());
        assert!(fallback_reason(
            exit(127),
            "error while loading shared libraries: libssl.so: cannot open shared object file"
        )
        .is_err());
        assert!(fallback_reason(
            exit(127),
            "error while loading shared libraries: libvulkan.so.1: cannot open shared object file"
        )
        .unwrap()
        .is_some());
    }
    #[cfg(windows)]
    #[test]
    fn windows_missing_dll_and_unsupported_instructions_can_use_cpu() {
        assert!(fallback_reason(exit(0xC000_0135_u32 as i32), "")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0xC000_001D_u32 as i32), "")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0xC000_0005_u32 as i32), "").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn bundled_cpu_is_selected_and_checked_before_starting_a_model() {
        use std::os::unix::fs::PermissionsExt;
        let directory =
            std::env::temp_dir().join(format!("ld-runtime-selection-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(directory.join("cpu")).unwrap();
        let primary = directory.join("llama-server");
        let cpu = directory.join("cpu/llama-server");
        fs::write(
            &primary,
            "#!/bin/sh\nprintf 'Available devices:\\n  (none)\\n'\n",
        )
        .unwrap();
        fs::write(
            &cpu,
            "#!/bin/sh\nprintf 'Available devices:\\n  (none)\\n'\n",
        )
        .unwrap();
        for binary in [&primary, &cpu] {
            fs::set_permissions(binary, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            directory.join("runtime-manifest.json"),
            r#"{"backend":"vulkan","fallback":{"backend":"cpu","executable":"cpu/llama-server"}}"#,
        )
        .unwrap();
        let selection = select(primary.clone(), &Settings::default()).unwrap();
        assert_eq!(selection.binary, cpu);
        assert!(selection
            .warning
            .unwrap()
            .contains("Using the bundled CPU runtime"));
        let explicit = Settings {
            runner_path: primary.to_string_lossy().into(),
            ..Default::default()
        };
        assert_eq!(select(primary.clone(), &explicit).unwrap().binary, primary);
        fs::write(&cpu, "#!/bin/sh\nexit 2\n").unwrap();
        assert!(select(primary, &Settings::default())
            .err()
            .unwrap()
            .contains("CPU runtime also failed"));
        fs::remove_dir_all(directory).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "Requires LLAMA_DECK_CPU_SMOKE_RUNTIME and LLAMA_DECK_TEST_MODEL"]
    async fn real_inference_after_missing_vulkan_loader_uses_cpu_runtime() {
        use std::os::unix::fs::PermissionsExt;
        let cpu = PathBuf::from(
            std::env::var_os("LLAMA_DECK_CPU_SMOKE_RUNTIME").expect("CPU binary required"),
        )
        .canonicalize()
        .unwrap();
        let model =
            PathBuf::from(std::env::var_os("LLAMA_DECK_TEST_MODEL").expect("Model required"))
                .canonicalize()
                .unwrap();
        let directory =
            std::env::temp_dir().join(format!("ld-real-cpu-fallback-{}", uuid::Uuid::new_v4()));
        let resources = directory.join("resources");
        let runtime = resources.join("runtimes");
        fs::create_dir_all(runtime.join("cpu")).unwrap();
        let primary = runtime.join("llama-server");
        let selected = runtime.join("cpu/llama-server");
        fs::write(&primary,"#!/bin/sh\necho 'error while loading shared libraries: libvulkan.so.1: cannot open shared object file' >&2\nexit 127\n").unwrap();
        fs::set_permissions(&primary, fs::Permissions::from_mode(0o755)).unwrap();
        fs::copy(&cpu, &selected).unwrap();
        fs::write(
            runtime.join("runtime-manifest.json"),
            r#"{"backend":"vulkan","fallback":{"backend":"cpu","executable":"cpu/llama-server"}}"#,
        )
        .unwrap();
        let data = directory.join("data");
        let state = crate::CoreState::new(data.clone(), resources).unwrap();
        struct Owned(crate::CoreState);
        impl Drop for Owned {
            fn drop(&mut self) {
                let _ = self.0.stop_runner();
            }
        }
        let owned = Owned(state.clone());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        state
            .persist_settings(Settings {
                api_port: port,
                context_size: 512,
                gpu_layers: "0".into(),
                download_directory: data.join("downloads").to_string_lossy().into(),
                model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
                model_profiles: vec![crate::settings::ModelProfile {
                    id: "cpu-smoke".into(),
                    api_alias: "cpu-smoke".into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
        state.start_runner().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !client
            .get(format!("{base}/health"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
        {
            assert!(Instant::now() < deadline, "CPU provider did not start");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let response=client.post(format!("{base}/v1/chat/completions")).json(&serde_json::json!({"model":"cpu-smoke","messages":[{"role":"user","content":"Say hello."}],"max_tokens":12,"temperature":0})).send().await.unwrap();
        assert!(response.status().is_success());
        let result: serde_json::Value = response.json().await.unwrap();
        assert!(result["usage"]["completion_tokens"].as_u64().unwrap() > 0);
        let snapshot = state.snapshot().await.unwrap();
        assert_eq!(
            snapshot["runner"]["runtimePath"].as_str(),
            selected.to_str()
        );
        assert!(snapshot["logs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["message"]
                .as_str()
                .is_some_and(|line| line.contains("Using the bundled CPU runtime"))));
        drop(owned);
        fs::remove_dir_all(directory).unwrap();
    }
}
