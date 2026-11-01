//! Optional fixed-purpose power sampler. Never grants the app general root access.
#[cfg(target_os = "macos")]
const DIRECTORY: &str = "/Library/Application Support/hStudio/Power";
#[cfg(target_os = "macos")]
const PLIST: &str = "/Library/LaunchDaemons/app.hstudio.power.plist";

#[cfg(target_os = "macos")]
fn current_directory() -> Option<&'static std::path::Path> {
    (crate::native_security::root_owned_paths(&[
        "/Library/Application Support", "/Library/Application Support/hStudio", DIRECTORY, PLIST,
    ]) && std::fs::read_to_string(PLIST).is_ok_and(|text| text.contains(&format!("{DIRECTORY}/sample.sh"))))
        .then(|| std::path::Path::new(DIRECTORY))
}

#[cfg(target_os = "macos")]
pub fn enabled() -> bool {
    current_directory().is_some()
}

#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
pub struct PowerSample {
    pub watts: Option<f64>,
    /// Percentage of the sampling interval in which the GPU was active.
    pub utilization_percent: Option<f64>,
}

#[cfg(target_os = "macos")]
pub fn sample() -> PowerSample {
    let directory = std::path::Path::new(DIRECTORY);
    read_sample(&directory.join("sample.txt"))
}

#[cfg(any(target_os = "macos", test))]
fn read_sample(path: &std::path::Path) -> PowerSample {
    use std::io::Read;
    let read = || -> Option<String> {
        let file = std::fs::File::open(path).ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file()
            || metadata.len() > 1_048_576
            || metadata.modified().ok()?.elapsed().ok()?.as_secs() > 30
        {
            return None;
        }
        let mut text = String::new();
        file.take(1_048_577).read_to_string(&mut text).ok()?;
        (text.len() <= 1_048_576).then_some(text)
    };
    let Some(text) = read() else {
        return PowerSample::default();
    };
    PowerSample {
        watts: parse_watts(&text),
        utilization_percent: parse_utilization(&text),
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_utilization(text: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("GPU HW active residency:")?.trim();
        let (value, _) = value.split_once('%')?;
        let percent = value.trim().parse::<f64>().ok()?;
        (percent.is_finite() && (0.0..=100.0).contains(&percent)).then_some(percent)
    })
}

#[cfg(any(target_os = "macos", test))]
fn parse_watts(text: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("GPU Power:")?.trim();
        let mut fields = value.split_whitespace();
        let amount = fields.next()?.parse::<f64>().ok()?;
        let watts = match fields.next()? {
            "mW" => amount / 1000.0,
            "W" => amount,
            _ => return None,
        };
        (watts.is_finite() && watts >= 0.0).then_some(watts)
    })
}

#[tauri::command]
pub async fn set_power_access(enabled: bool) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = enabled;
        Err("This system does not support the optional power sampler.".into())
    }
    #[cfg(target_os = "macos")]
    {
        // All installed paths, executable arguments and script bytes are fixed.
        // No app binary, user-writable script, password or sudoers rule is installed.
        fn quote(value: &str) -> String {
            format!("'{}'", value.replace('\'', "'\\''"))
        }
        let script = "#!/bin/sh\nset -eu\numask 022\ncd '/Library/Application Support/hStudio/Power'\n/usr/bin/powermetrics --samplers gpu_power -i 2000 -n 1 > sample.next 2>/dev/null\n/bin/mv -f sample.next sample.txt\n";
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>Label</key><string>app.hstudio.power</string><key>ProgramArguments</key><array><string>/bin/sh</string><string>/Library/Application Support/hStudio/Power/sample.sh</string></array><key>RunAtLoad</key><true/><key>StartInterval</key><integer>10</integer><key>ProcessType</key><string>Background</string></dict></plist>"#;
        let shell = if enabled {
            format!("set -eu\n[ ! -L {dir} ] || exit 1\n/bin/mkdir -p {dir}\n/usr/sbin/chown root:wheel {dir}\n/bin/chmod 755 {dir}\nif /bin/launchctl print system/app.hstudio.power >/dev/null 2>&1; then /bin/launchctl bootout system/app.hstudio.power; fi\n/bin/rm -f {dir}/sample.sh {dir}/sample.next {dir}/sample.txt {plist_path}\n/usr/bin/printf %s {script} > {dir}/sample.sh\n/usr/bin/printf %s {plist} > {plist_path}\n/usr/sbin/chown root:wheel {dir}/sample.sh {plist_path}\n/bin/chmod 644 {dir}/sample.sh {plist_path}\n/bin/launchctl bootstrap system {plist_path} || {{ /bin/rm -f {plist_path}; exit 1; }}", dir=quote(DIRECTORY), plist_path=quote(PLIST), script=quote(script), plist=quote(plist))
        } else if current_directory().is_some() {
            format!("set -eu\nif /bin/launchctl print system/app.hstudio.power >/dev/null 2>&1; then /bin/launchctl bootout system/app.hstudio.power; fi\n/bin/rm -f {plist} {dir}/sample.sh {dir}/sample.next {dir}/sample.txt\n/bin/rmdir {dir} 2>/dev/null || true", plist=quote(PLIST), dir=quote(DIRECTORY))
        } else {
            String::new()
        };
        let shell = if enabled {
            // Never write a root-owned helper through a user-writable parent.
            let parent_check = "set -eu\nfor path in '/Library/Application Support' '/Library/Application Support/hStudio'; do\n[ ! -L \"$path\" ] || exit 1\nif [ ! -e \"$path\" ]; then /usr/bin/install -d -o root -g wheel -m 755 \"$path\"; fi\n[ -d \"$path\" ] && [ \"$(/usr/bin/stat -f %u \"$path\")\" = 0 ] || exit 1\nmode=$(/usr/bin/stat -f %Lp \"$path\")\n[ $((0$mode & 0022)) = 0 ] || exit 1\ndone\n";
            parent_check.to_string() + &shell
        } else { shell };
        if shell.is_empty() { return Ok(()); }
        let apple = format!(
            "do shell script \"{}\" with administrator privileges",
            shell.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let output = tokio::process::Command::new("/usr/bin/osascript")
            .args(["-e", &apple])
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_residency_requires_explicit_valid_percent() {
        assert_eq!(
            parse_utilization(
                "GPU HW active residency:  16.27% (444 MHz: 16%)\nGPU idle residency: 83.73%"
            ),
            Some(16.27)
        );
        assert_eq!(parse_utilization("GPU HW active residency: 0%"), Some(0.0));
        assert_eq!(
            parse_utilization("GPU HW active residency: 100.0%"),
            Some(100.0)
        );
        for invalid in [
            "GPU HW active residency: 16.27",
            "GPU HW active residency: -1%",
            "GPU HW active residency: 100.01%",
            "GPU HW active residency: NaN%",
            "GPU HW active residency: inf%",
            "GPU idle residency: 83.73%",
        ] {
            assert_eq!(parse_utilization(invalid), None);
        }
    }
    #[test]
    fn helper_sample_is_fresh_bounded_and_keeps_missing_fields_unknown() {
        use std::{
            fs,
            time::{Duration, SystemTime},
        };
        let path = std::env::temp_dir().join(format!("h-studio-power-{}", uuid::Uuid::new_v4()));
        fs::write(&path, "GPU Power: 404 mW\nGPU HW active residency: 16.27%").unwrap();
        let sample = read_sample(&path);
        assert_eq!(sample.watts, Some(0.404));
        assert_eq!(sample.utilization_percent, Some(16.27));
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(40)),
        )
        .unwrap();
        let sample = read_sample(&path);
        assert_eq!(sample.watts, None);
        assert_eq!(sample.utilization_percent, None);
        fs::write(&path, "GPU Power: 0 mW").unwrap();
        assert_eq!(read_sample(&path).watts, Some(0.0));
        assert_eq!(read_sample(&path).utilization_percent, None);
        file.set_len(1_048_577).unwrap();
        assert_eq!(read_sample(&path).watts, None);
        fs::remove_file(&path).unwrap();
        assert_eq!(read_sample(&path).utilization_percent, None);
    }
    #[test]
    fn power_is_gpu_only_with_explicit_units() {
        assert_eq!(
            parse_watts("CPU Power: 999 mW\nGPU Power: 1250 mW"),
            Some(1.25)
        );
        assert_eq!(parse_watts("GPU Power: 0 mW"), Some(0.0));
        assert_eq!(parse_watts("GPU Power: 2.5 W"), Some(2.5));
        for invalid in [
            "GPU Power: NaN W",
            "GPU Power: -2 W",
            "GPU Power: 42",
            "CPU Power: 100 mW",
        ] {
            assert_eq!(parse_watts(invalid), None);
        }
    }
}
