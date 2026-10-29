//! Optional fixed-purpose power sampler. Never grants the app general root access.
#[cfg(target_os = "macos")]
const DIRECTORY: &str = "/Library/Application Support/Llama Deck Power";
#[cfg(target_os = "macos")]
const PLIST: &str = "/Library/LaunchDaemons/app.llamadeck.power.plist";

pub fn enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::path::Path::new(PLIST).is_file()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
pub fn watts() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        let path = std::path::Path::new(DIRECTORY).join("sample.txt");
        let metadata = std::fs::metadata(&path).ok()?;
        if metadata.modified().ok()?.elapsed().ok()?.as_secs() > 30 {
            return None;
        }
        if metadata.len() > 1_048_576 {
            return None;
        }
        parse_watts(&std::fs::read_to_string(path).ok()?)
    }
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
        let script = "#!/bin/sh\nset -eu\numask 022\ncd '/Library/Application Support/Llama Deck Power'\n/usr/bin/powermetrics --samplers gpu_power -i 2000 -n 1 > sample.next 2>/dev/null\n/bin/mv -f sample.next sample.txt\n";
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>Label</key><string>app.llamadeck.power</string><key>ProgramArguments</key><array><string>/bin/sh</string><string>/Library/Application Support/Llama Deck Power/sample.sh</string></array><key>RunAtLoad</key><true/><key>StartInterval</key><integer>10</integer><key>ProcessType</key><string>Background</string></dict></plist>"#;
        let shell = if enabled {
            format!("set -eu\n[ ! -L {dir} ] || exit 1\n/bin/mkdir -p {dir}\n/usr/sbin/chown root:wheel {dir}\n/bin/chmod 755 {dir}\nif /bin/launchctl print system/app.llamadeck.power >/dev/null 2>&1; then /bin/launchctl bootout system/app.llamadeck.power; fi\n/bin/rm -f {dir}/sample.sh {dir}/sample.next {dir}/sample.txt {plist_path}\n/usr/bin/printf %s {script} > {dir}/sample.sh\n/usr/bin/printf %s {plist} > {plist_path}\n/usr/sbin/chown root:wheel {dir}/sample.sh {plist_path}\n/bin/chmod 644 {dir}/sample.sh {plist_path}\n/bin/launchctl bootstrap system {plist_path} || {{ /bin/rm -f {plist_path}; exit 1; }}", dir=quote(DIRECTORY), plist_path=quote(PLIST), script=quote(script), plist=quote(plist))
        } else {
            format!("set -eu\nif /bin/launchctl print system/app.llamadeck.power >/dev/null 2>&1; then /bin/launchctl bootout system/app.llamadeck.power; fi\n/bin/rm -f {}\n/bin/rm -rf {}", quote(PLIST), quote(DIRECTORY))
        };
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
