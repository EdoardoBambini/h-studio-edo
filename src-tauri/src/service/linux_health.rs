//! Read-only interpretation of systemd's last execution result. Capability to
//! control a stopped unit is separate from a confirmed failed startup.
use std::collections::BTreeMap;

pub(super) fn startup_issue(description: &str) -> Option<String> {
    let fields: BTreeMap<_, _> = description
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let value = |name| fields.get(name).copied().unwrap_or("");
    if value("MainPID").parse::<u32>().is_ok_and(|pid| pid > 1) {
        return None;
    }
    let result = value("Result");
    let failed = value("ActiveState") == "failed"
        || (matches!(value("ActiveState"), "inactive" | "activating")
            && !result.is_empty()
            && result != "success");
    if !failed {
        return None;
    }
    let status = value("ExecMainStatus")
        .parse::<i32>()
        .ok()
        .filter(|code| *code != 0);
    let details = match (result.is_empty(), status) {
        (false, Some(code)) => format!("{result}, status {code}"),
        (false, None) => result.to_owned(),
        (true, Some(code)) => format!("status {code}"),
        (true, None) => "failed".into(),
    };
    Some(format!("The provider's systemd service could not start ({details}). Repair provider setup in Settings and inspect the runtime log in Home for the startup details."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopped_or_starting_units_do_not_inherit_old_failures() {
        assert!(
            startup_issue("ActiveState=inactive\nResult=success\nExecMainStatus=0\nMainPID=0")
                .is_none()
        );
        assert!(startup_issue(
            "ActiveState=active\nResult=exit-code\nExecMainStatus=203\nMainPID=123"
        )
        .is_none());
        assert!(startup_issue(
            "ActiveState=activating\nResult=success\nExecMainStatus=0\nMainPID=0"
        )
        .is_none());
        assert!(startup_issue("").is_none());
    }
    #[test]
    fn confirmed_exec_failures_and_restart_loops_remain_visible() {
        for state in ["failed", "inactive", "activating"] {
            let message = startup_issue(&format!(
                "ActiveState={state}\nResult=exit-code\nExecMainStatus=203\nMainPID=0"
            ))
            .unwrap();
            assert!(message.contains("status 203"));
        }
        assert!(
            startup_issue("ActiveState=failed\nResult=resources\nExecMainStatus=0\nMainPID=0")
                .unwrap()
                .contains("resources")
        );
    }
}
