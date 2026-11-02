//! Structural checks for the fixed Linux integration owned by one account.
//! Branding comments are not installation identifiers. None of these readers
//! execute unit commands, shell helpers, JavaScript or PolicyKit actions.
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

pub(super) fn account_name(uid: u32) -> Option<String> {
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let error = unsafe {
            libc::getpwuid_r(
                uid,
                &mut record,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if error == libc::ERANGE && buffer.len() < 1024 * 1024 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if error != 0 || result.is_null() || record.pw_name.is_null() || record.pw_uid != uid {
            return None;
        }
        return unsafe { std::ffi::CStr::from_ptr(record.pw_name) }
            .to_str()
            .ok()
            .map(str::to_owned);
    }
}

/// Parse only the unit syntax emitted by this application. Refuse overrides,
/// resets and auxiliary Exec directives rather than resolving systemd's richer
/// command language, substitutions or multiple-command semantics ourselves.
pub(super) fn unit_identity(text: &str, uid: u32, expected_data: &Path) -> bool {
    if uid == 0 || text.len() > 128 * 1024 || !safe_absolute(expected_data) {
        return false;
    }
    let Some(fields) = unit_fields(text) else {
        return false;
    };
    let value = |section: &str, key: &str| {
        fields
            .get(&(section.to_owned(), key.to_owned()))
            .map(String::as_str)
    };
    let user = uid.to_string();
    if value("Service", "User") != Some(user.as_str())
        || value("Service", "Type") != Some("simple")
        || value("Service", "NoNewPrivileges") != Some("true")
        || value("Service", "KillMode") != Some("control-group")
        || value("Service", "PrivateTmp") != Some("true")
        || value("Service", "ProtectSystem") != Some("full")
        || value("Install", "WantedBy") != Some("multi-user.target")
        || fields.keys().any(|(section, key)| {
            section == "Service"
                && (key == "Group" || (key.starts_with("Exec") && key != "ExecStart"))
        })
    {
        return false;
    }
    let Some(command) = value("Service", "ExecStart") else {
        return false;
    };
    let Some(args) = exec_words(command) else {
        return false;
    };
    if args.len() != 6
        || args[1] != "--headless"
        || args[2] != "--data-dir"
        || args[4] != "--resources"
    {
        return false;
    }
    let executable = Path::new(&args[0]);
    let data = Path::new(&args[3]);
    let resources = Path::new(&args[5]);
    safe_absolute(executable)
        && executable
            .file_name()
            .is_some_and(|name| name == "h-studio")
        && safe_absolute(data)
        && resource_identity(data) == resource_identity(expected_data)
        && safe_absolute(resources)
        && command
            == format!(
                "{} --headless --data-dir {} --resources {}",
                exec_path(&args[0]),
                exec_path(&args[3]),
                exec_path(&args[5])
            )
}

fn unit_fields(text: &str) -> Option<BTreeMap<(String, String), String>> {
    let mut fields = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_owned();
            if section.is_empty() {
                return None;
            }
        } else {
            if section.is_empty() || line.ends_with('\\') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            if key.trim().is_empty()
                || fields
                    .insert(
                        (section.clone(), key.trim().to_owned()),
                        value.trim().to_owned(),
                    )
                    .is_some()
            {
                return None;
            }
        }
    }
    Some(fields)
}

fn exec_words(command: &str) -> Option<Vec<String>> {
    let mut words = vec![];
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut characters = command.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => match characters.next()? {
                escaped @ ('\\' | '"') => word.push(escaped),
                _ => return None,
            },
            '\\' => return None,
            '%' | '$' => {
                if characters.next()? != character {
                    return None;
                }
                word.push(character);
                started = true;
            }
            character if character.is_ascii_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            character => {
                word.push(character);
                started = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if started {
        words.push(word);
    }
    Some(words)
}

fn exec_path(path: &str) -> String {
    format!(
        "\"{}\"",
        path.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$")
    )
}

fn safe_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .as_os_str()
            .to_string_lossy()
            .contains(['\0', '\r', '\n'])
}

fn resource_identity(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let mut ancestor = path;
    while let Some(parent) = ancestor.parent() {
        if let (Ok(canonical), Ok(relative)) = (parent.canonicalize(), path.strip_prefix(parent)) {
            return lexical_path(&canonical.join(relative));
        }
        ancestor = parent;
    }
    lexical_path(path)
}

fn lexical_path(path: &Path) -> PathBuf {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            component => resolved.push(component.as_os_str()),
        }
    }
    resolved
}

pub(super) fn boot_identity(text: &str, uid: u32) -> bool {
    if uid == 0 || text.len() > 128 * 1024 || !text.starts_with("#!/bin/bash\n") {
        return false;
    }
    let assignments = [
        ("unit_name", format!("h-studio-{uid}.service")),
        (
            "unit_path",
            format!("/etc/systemd/system/h-studio-{uid}.service"),
        ),
        (
            "helper_path",
            format!("/usr/local/libexec/h-studio/boot-{uid}"),
        ),
        ("lock_directory", "/run/h-studio".into()),
    ];
    if assignments.into_iter().any(|(name, value)| {
        let prefix = format!("{name}=");
        let values: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter_map(|line| line.strip_prefix(&prefix))
            .collect();
        values != [value.as_str()]
    }) {
        return false;
    }
    let compact = compact_code(text, '#');
    let guard = compact_code(&format!("if [[ $# -ne 1 || ( $1 != enable && $1 != disable ) || $(id -u) != 0 || ${{PKEXEC_UID:-}} != {uid} ]]; then"),'#');
    let bounded = compact_code("systemctl_safe() { /usr/bin/timeout --signal=TERM --kill-after=5s 45s /usr/bin/systemctl \"$@\"; }",'#');
    compact.contains(&guard)
        && compact.matches("systemctl_safe()").count() == 1
        && compact.contains(&bounded)
        && compact.contains("systemctl_safe\"$1\"\"$unit_name\"")
        && compact
            .contains("fragment=$(systemctl_safeshow--property=FragmentPath--value\"$unit_name\")")
        && compact.contains("[[$fragment==\"$unit_path\"]]")
}

pub(super) fn policy_identity(text: &str, uid: u32) -> bool {
    if uid == 0 || text.len() > 128 * 1024 {
        return false;
    }
    let Some(mut clean) = xml_without_comments(text) else {
        return false;
    };
    for tag in ["description", "message"] {
        let opening = format!("<{tag}>");
        let closing = format!("</{tag}>");
        if clean.matches(&opening).count() != 1 || clean.matches(&closing).count() != 1 {
            return false;
        }
        let Some(start) = clean.find(&opening).map(|offset| offset + opening.len()) else {
            return false;
        };
        let Some(end) = clean[start..].find(&closing).map(|offset| start + offset) else {
            return false;
        };
        if clean[start..end].contains('<') {
            return false;
        }
        clean.replace_range(start..end, "");
    }
    let expected = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN" "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig><action id="io.hstudio.service.boot-{uid}"><description></description><message></message>
<defaults><allow_any>no</allow_any><allow_inactive>no</allow_inactive><allow_active>no</allow_active></defaults>
<annotate key="org.freedesktop.policykit.exec.path">/usr/local/libexec/h-studio/boot-{uid}</annotate></action></policyconfig>"#
    );
    compact_xml(&clean) == compact_xml(&expected)
}

fn xml_without_comments(text: &str) -> Option<String> {
    let mut clean = text.to_owned();
    while let Some(start) = clean.find("<!--") {
        let end = clean[start + 4..].find("-->")? + start + 7;
        if clean[start + 4..end - 3].contains("<!--") {
            return None;
        }
        clean.replace_range(start..end, "");
    }
    Some(clean)
}

fn compact_xml(text: &str) -> Option<String> {
    let mut output = String::new();
    let mut remaining = text;
    while let Some(start) = remaining.find('<') {
        let body = &remaining[..start];
        if !body.trim().is_empty() {
            output.push_str(body);
        }
        let mut quoted = None;
        let mut end = None;
        for (offset, character) in remaining[start..].char_indices() {
            if let Some(quote) = quoted {
                if character == quote {
                    quoted = None;
                }
                output.push(character);
            } else {
                match character {
                    '"' | '\'' => {
                        quoted = Some(character);
                        output.push(character);
                    }
                    '>' => {
                        output.push('>');
                        end = Some(start + offset + 1);
                        break;
                    }
                    character if character.is_ascii_whitespace() => {}
                    character => output.push(character),
                }
            }
        }
        remaining = &remaining[end?..];
    }
    if !remaining.trim().is_empty() {
        output.push_str(remaining);
    }
    Some(output)
}

pub(super) fn rule_identity(text: &str, uid: u32, username: &str) -> bool {
    if uid == 0 || text.len() > 128 * 1024 || !valid_username(username) {
        return false;
    }
    let expected = format!(
        r#"polkit.addRule(function(action, subject) {{
    if (subject.user !== "{username}") return;
    if (action.id === "org.freedesktop.systemd1.manage-units" &&
        action.lookup("unit") === "h-studio-{uid}.service" &&
        (action.lookup("verb") === "start" || action.lookup("verb") === "stop")) {{
        return polkit.Result.YES;
    }}
    if (action.id === "io.hstudio.service.boot-{uid}" &&
        action.lookup("program") === "/usr/local/libexec/h-studio/boot-{uid}") {{
        return polkit.Result.YES;
    }}
}});"#
    );
    compact_code(text, '/') == compact_code(&expected, '/')
}

fn valid_username(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.enumerate().all(|(offset, byte)| {
            byte.is_ascii_alphanumeric()
                || b"_.-".contains(&byte)
                || (byte == b'$' && offset + 2 == name.len())
        })
}

fn compact_code(text: &str, comment: char) -> String {
    let mut output = String::new();
    for line in text.lines().filter(|line| {
        let line = line.trim_start();
        !(if comment == '/' {
            line.starts_with("//")
        } else {
            line.starts_with(comment)
        })
    }) {
        let mut quoted = None;
        let mut escaped = false;
        for character in line.chars() {
            if let Some(quote) = quoted {
                output.push(character);
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == quote {
                    quoted = None;
                }
            } else if matches!(character, '\'' | '"') {
                quoted = Some(character);
                output.push(character);
            } else if !character.is_ascii_whitespace() {
                output.push(character);
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    const INSTALLER: &str = include_str!("../../scripts/install-system-service.sh");

    fn unit(data: &Path) -> String {
        format!("# hStudio managed service; UID=501\n[Unit]\nDescription=arbitrary label\n[Service]\nType=simple\nUser=501\nExecStart={} --headless --data-dir {} --resources {}\nKillMode=control-group\nNoNewPrivileges=true\nPrivateTmp=true\nProtectSystem=full\n[Install]\nWantedBy=multi-user.target\n",exec_path("/old/app/h-studio"),exec_path(&data.to_string_lossy()),exec_path("/old/resources"))
    }
    fn emitted(start: &str, end: &str) -> String {
        INSTALLER
            .split_once(start)
            .unwrap()
            .1
            .split_once(end)
            .unwrap()
            .0
            .to_owned()
    }
    fn boot() -> String {
        emitted("<<'BOOT'\n", "\nBOOT\n").replace("@UID@", "501")
    }
    fn policy() -> String {
        emitted("<<POLICY\n", "\nPOLICY\n")
            .replace("$target_uid", "501")
            .replace("$boot_path", "/usr/local/libexec/h-studio/boot-501")
            .replace("$integration_marker", "# mutable brand comment")
    }
    fn rule() -> String {
        emitted("<<RULE\n", "\nRULE\n")
            .replace("$integration_marker", "// mutable brand comment")
            .replace("$target_uid", "501")
            .replace("$username", "qa")
            .replace("$unit_name", "h-studio-501.service")
            .replace("$boot_path", "/usr/local/libexec/h-studio/boot-501")
    }

    #[test]
    fn brand_comments_do_not_identify_the_installation() {
        let data = Path::new("/home/qa/.local/share/hStudio");
        for label in ["hStudio", "H Studio", ""] {
            assert!(unit_identity(
                &unit(data).replace(
                    "hStudio managed service",
                    &format!("{label} managed service")
                ),
                501,
                data
            ));
            assert!(boot_identity(&boot().replace("hStudio", label), 501));
            assert!(policy_identity(
                &policy().replace("mutable brand comment", label),
                501
            ));
            assert!(rule_identity(
                &rule().replace("mutable brand comment", label),
                501,
                "qa"
            ));
        }
        let bare_unit = unit(data)
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(unit_identity(&bare_unit, 501, data));
        let bare_boot = boot()
            .lines()
            .filter(|line| line.starts_with("#!") || !line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(boot_identity(&bare_boot, 501));
    }

    #[test]
    fn unit_rejects_other_accounts_paths_commands_and_directives() {
        let data = Path::new("/home/qa/.local/share/hStudio");
        let original = unit(data);
        for (before, after) in [
            ("User=501", "User=502"),
            ("Type=simple", "Type=forking"),
            ("--resources", "--other"),
            ("h-studio\" --headless", "other\" --headless"),
            ("NoNewPrivileges=true", "NoNewPrivileges=false"),
            ("KillMode=control-group", "KillMode=process"),
            ("--headless", "--headless --unexpected"),
        ] {
            assert!(
                !unit_identity(&original.replace(before, after), 501, data),
                "{before}"
            );
        }
        for extra in [
            "User=501",
            "Group=root",
            "ExecStartPre=/bin/true",
            "ExecStop=/bin/true",
        ] {
            assert!(
                !unit_identity(
                    &original.replace("[Service]", &format!("[Service]\n{extra}")),
                    501,
                    data
                ),
                "{extra}"
            );
        }
        assert!(!unit_identity(&original, 502, data));
        assert!(!unit_identity(&original, 501, Path::new("/other/data")));
    }

    #[test]
    fn systemd_literals_preserve_spaces_quotes_backslashes_and_expansion_characters() {
        let data = Path::new("/home/qa/data with \"quotes\" \\ literal% $HOME");
        assert!(unit_identity(&unit(data), 501, data));
        assert!(!unit_identity(
            &unit(data).replace("$$HOME", "$HOME"),
            501,
            data
        ));
        assert!(!unit_identity(
            &unit(data).replace("literal%%", "literal%"),
            501,
            data
        ));
    }

    #[test]
    fn boot_helper_checks_machine_account_and_bounded_operations() {
        let original = boot();
        assert!(boot_identity(&original, 501));
        assert!(!boot_identity(&original, 502));
        for (before, after) in [
            ("$1 != disable", "$1 != stop"),
            ("PKEXEC_UID:-} != 501", "PKEXEC_UID:-} != 502"),
            ("unit_name=h-studio-501.service", "unit_name=sshd.service"),
            (
                "helper_path=/usr/local/libexec/h-studio/boot-501",
                "helper_path=/bin/bash",
            ),
            ("--kill-after=5s 45s", "--kill-after=5s 999s"),
        ] {
            assert!(
                !boot_identity(&original.replace(before, after), 501),
                "{before}"
            );
        }
        assert!(!boot_identity(
            &(original + "\nunit_name=another.service\n"),
            501
        ));
    }

    #[test]
    fn policy_and_rule_reject_extra_grants_foreign_actions_and_values() {
        let original = policy();
        assert!(policy_identity(&original, 501));
        for (before, after) in [
            ("boot-501", "boot-502"),
            ("<allow_any>no</allow_any>", "<allow_any>yes</allow_any>"),
            ("/usr/local/libexec/h-studio/boot-501", "/bin/bash"),
            (
                "id=\"io.hstudio.service.boot-501\"",
                "id=\"io.hstudio.service. boot-501\"",
            ),
        ] {
            assert!(
                !policy_identity(&original.replace(before, after), 501),
                "{before}"
            );
        }
        assert!(!policy_identity(
            &original.replace("</policyconfig>", "<action id=\"other\"/></policyconfig>"),
            501
        ));
        let original = rule();
        assert!(rule_identity(&original, 501, "qa"));
        for (before, after) in [
            ("\"qa\"", "\"another\""),
            ("\"start\"", "\"restart\""),
            ("boot-501", "boot-502"),
            ("h-studio-501.service", "sshd.service"),
            ("/usr/local/libexec/h-studio/boot-501", "/bin/bash"),
        ] {
            assert!(
                !rule_identity(&original.replace(before, after), 501, "qa"),
                "{before}"
            );
        }
        assert!(!rule_identity(
            &(original + "\npolkit.addRule(function(){return polkit.Result.YES;});"),
            501,
            "qa"
        ));
    }

    #[test]
    fn current_account_lookup_does_not_use_environment_identity() {
        let uid = unsafe { libc::geteuid() };
        assert!(account_name(uid).is_some_and(|name| !name.is_empty()));
    }
}
