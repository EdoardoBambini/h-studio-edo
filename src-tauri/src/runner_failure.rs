//! Stable, non-sensitive explanations for failures from our owned runtime.
//! Never return raw subprocess logs through an inference API: they contain paths.
use super::LogEntry;
use chrono::{DateTime, Utc};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub(crate) struct FailureReason {
    pub kind: &'static str,
    pub message: &'static str,
}
pub(crate) fn classify(message: &str) -> Option<FailureReason> {
    let text = message.to_ascii_lowercase();
    if text.contains("type_q4_0_4_4 removed")
        || text.contains("type_q4_0_4_8 removed")
        || text.contains("type_q4_0_8_8 removed")
    {
        Some(FailureReason {kind: "unsupported_quantization", message: "This GGUF uses a removed repacked quantization. Download the standard Q4_0 version instead; renaming the file does not convert it."})
    } else if text.contains("type_iq4_nl_4_4 removed")
        || text.contains("type_iq4_nl_4_8 removed")
        || text.contains("type_iq4_nl_8_8 removed")
    {
        Some(FailureReason {kind: "unsupported_quantization", message: "This GGUF uses a removed repacked quantization. Download the standard IQ4_NL version instead; renaming the file does not convert it."})
    } else if text.contains("out of memory")
        || text.contains("cuda_error_out_of_memory")
        || text.contains("erroroutofdevicememory")
        || text.contains("failed to allocate")
        || text.contains("cannot allocate memory")
    {
        Some(FailureReason {kind: "insufficient_memory", message: "The model could not allocate enough memory. Use a smaller model, reduce context or GPU layers, or close other applications."})
    } else if text.contains("unknown model architecture")
        || text.contains("unsupported model architecture")
    {
        Some(FailureReason {kind: "unsupported_architecture", message: "This model architecture is not supported by the installed inference runtime."})
    } else if text.contains("missing tensor")
        || (text.contains("tensor '") && text.contains("' not found"))
    {
        Some(FailureReason {kind: "missing_tensors", message: "The GGUF is missing tensors required by this architecture. Check that it is a complete model rather than an auxiliary, and that all split files are present."})
    } else if text.contains("invalid device") || text.contains("unknown device") || text.contains("device not found") {
        Some(FailureReason {kind: "device_unavailable", message: "The selected inference device is unavailable. Choose Auto or a device currently listed in Settings, and check its acceleration module."})
    } else if text.contains("wrong shape") || text.contains("tensor shape mismatch") || text.contains("invalid tensor shape") {
        Some(FailureReason {kind: "tensor_shape_mismatch", message: "The tensor shapes do not match this model architecture or auxiliary. Check the model conversion and choose a helper trained for this primary model."})
    } else if text.contains("invalid magic") || text.contains("invalid gguf") {
        Some(FailureReason {kind: "invalid_gguf", message: "The model file is not a valid GGUF. Download it again and check that the download completed."})
    } else if text.contains("error while loading shared libraries")
        || text.contains("library not loaded:")
        || text.contains("the code execution cannot proceed because")
    {
        Some(FailureReason {kind: "missing_runtime_library", message: "The inference runtime could not load a required library. Reinstall its acceleration module or use the bundled CPU runtime."})
    } else if text.contains("permission denied") || text.contains("access is denied") {
        Some(FailureReason {kind: "model_access_denied", message: "The provider cannot access the model files. Check the files' permissions for the account running the provider."})
    } else {
        None
    }
}

fn explanation(message: &str) -> Option<&'static str> {
    classify(message).map(|reason| reason.message)
}

fn spawn(message: &str) -> Option<(&str, u16)> {
    let tail = message.split_once("spawning server instance with name=")?.1;
    let (alias, port) = tail.split_once(" on port ")?;
    Some((alias, port.split_whitespace().next()?.parse().ok()?))
}
fn child_port(message: &str) -> Option<u16> {
    let rest = message.trim_start().strip_prefix('[')?;
    rest.split_once(']')?.0.trim().parse().ok()
}

/// Only a cause emitted by the latest matching child attempt during this request
/// can explain its generic failure. Different profiles and stale logs never do.
#[cfg(test)]
pub(crate) fn model_explanation(logs: &VecDeque<LogEntry>, alias: &str, since: DateTime<Utc>) -> Option<&'static str> {
    model_diagnosis(logs, alias, since).map(|reason| reason.message)
}
pub(crate) fn model_diagnosis(
    logs: &VecDeque<LogEntry>,
    alias: &str,
    since: DateTime<Utc>,
) -> Option<FailureReason> {
    let (start, port, end) = child_attempt(logs, alias, since)?;
    child_logs(logs, start, port, end)
        .filter(|entry| in_request(entry, since))
        .rev()
        .find_map(|entry| classify(&entry.message))
}

/// Runtime recovery requires a ready child and a terminal compute/transport
/// failure. Startup allocation errors and output from a different child are
/// never evidence that an already-loaded model failed.
pub(crate) fn runtime_oom(logs: &VecDeque<LogEntry>, alias: &str, since: DateTime<Utc>) -> bool {
    let Some(mut entries) = ready_child_logs(logs, alias, since) else {
        return false;
    };
    entries
        .find_map(|entry| {
            if device_lost(&entry.message) {
                Some(false)
            } else if allocation_failure(&entry.message) {
                Some(true)
            } else {
                None
            }
        })
        .unwrap_or(false)
}

pub(crate) fn child_ready(logs: &VecDeque<LogEntry>, alias: &str, since: DateTime<Utc>) -> bool {
    let Some((start, port, end)) = child_attempt(logs, alias, since) else {
        return false;
    };
    child_logs(logs, start, port, end).any(|entry| loaded(entry) && in_request(entry, since))
}

fn loaded(entry: &LogEntry) -> bool {
    entry
        .message
        .split_whitespace()
        .rev()
        .take(2)
        .eq(["loaded", "model"])
}

fn ready_child_logs<'a>(
    logs: &'a VecDeque<LogEntry>,
    alias: &str,
    since: DateTime<Utc>,
) -> Option<impl Iterator<Item = &'a LogEntry>> {
    let (start, port, end) = child_attempt(logs, alias, since)?;
    let mut entries = child_logs(logs, start, port, end);
    entries.find(|entry| loaded(entry))?;
    Some(entries.filter(move |entry| in_request(entry, since)).rev())
}

fn device_lost(message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    text.contains("errordevicelost") || text.contains("vk_error_device_lost")
}

pub(crate) fn allocation_failure(message: &str) -> bool {
    if device_lost(message) {
        return false;
    }
    let text = message.trim().to_ascii_lowercase();
    [
        "vk_error_out_of_device_memory",
        "erroroutofdevicememory",
        "vk_error_out_of_host_memory",
        "erroroutofhostmemory",
        "cudaerrormemoryallocation",
        "cuda_error_out_of_memory",
        "hiperroroutofmemory",
        "hip_error_out_of_memory",
        "mtlcommandbuffererroroutofmemory",
        "cannot allocate memory",
    ]
    .iter()
    .any(|marker| text.contains(marker))
        || text.ends_with("failed to allocate graph")
        || text.ends_with("ggml status: error (failed to allocate memory)")
        || text == "out of memory"
        || text.ends_with(": out of memory")
}

fn in_request(entry: &LogEntry, since: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&entry.timestamp).is_ok_and(|time| time >= since)
}

fn child_logs(
    logs: &VecDeque<LogEntry>,
    start: usize,
    port: u16,
    end: usize,
) -> impl DoubleEndedIterator<Item = &LogEntry> {
    logs.iter()
        .skip(start + 1)
        .take(end - start - 1)
        .filter(move |entry| child_port(&entry.message) == Some(port))
}

fn child_attempt(
    logs: &VecDeque<LogEntry>,
    alias: &str,
    since: DateTime<Utc>,
) -> Option<(usize, u16, usize)> {
    let (start, port) = logs.iter().enumerate().rev().find_map(|(index, entry)| {
        spawn(&entry.message)
            .filter(|(name, _)| *name == alias)
            .map(|(_, port)| (index, port))
    })?;
    // The router's generic error identifies an alias, not a child attempt.
    // A different request can already have retried that alias by the time its
    // predecessor's HTTP response reaches us. With overlapping attempts, keep
    // the original error instead of borrowing the newer child's explanation.
    let latest_started_during_request =
        DateTime::parse_from_rfc3339(&logs[start].timestamp).is_ok_and(|time| time >= since);
    for (previous, previous_port) in
        logs.iter()
            .enumerate()
            .take(start)
            .rev()
            .filter_map(|(index, entry)| {
                spawn(&entry.message)
                    .filter(|(name, _)| *name == alias)
                    .map(|(_, port)| (index, port))
            })
    {
        let previous_started_during_request =
            DateTime::parse_from_rfc3339(&logs[previous].timestamp).is_ok_and(|time| time >= since);
        let previous_still_emitting = logs
            .iter()
            .skip(previous + 1)
            // Different pipe readers can deliver the older child's stderr
            // after the newer spawn record. If that spawn is in this request's
            // window, either attempt could have produced its generic failure.
            // Check every older attempt, not only the immediate predecessor.
            // A child already known before admission is the one this request
            // joins; sequential reuse of an old port alone is not ambiguity.
            .take(if latest_started_during_request {
                logs.len() - previous - 1
            } else {
                start - previous - 1
            })
            .any(|entry| {
                child_port(&entry.message) == Some(previous_port)
                    && DateTime::parse_from_rfc3339(&entry.timestamp)
                        .is_ok_and(|time| time >= since)
            });
        if previous_started_during_request || previous_still_emitting {
            return None;
        }
    }
    let end = logs
        .iter()
        .enumerate()
        .skip(start + 1)
        .find_map(|(index, entry)| {
            spawn(&entry.message)
                .filter(|(_, candidate)| *candidate == port)
                .map(|_| index)
        })
        .unwrap_or(logs.len());
    Some((start, port, end))
}

/// A provider process failure may use its own current fatal diagnostics, but
/// never a model child's output or a previous provider instance's failure.
pub(crate) fn provider_explanation(
    logs: &VecDeque<LogEntry>,
    since: DateTime<Utc>,
) -> Option<&'static str> {
    logs.iter()
        .rev()
        .filter(|entry| {
            child_port(&entry.message).is_none()
                && !entry.message.contains("got exception:")
                && DateTime::parse_from_rfc3339(&entry.timestamp).is_ok_and(|time| time >= since)
        })
        .find_map(|entry| explanation(&entry.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    fn entry(time: DateTime<Utc>, text: &str) -> LogEntry {
        LogEntry {
            timestamp: time.to_rfc3339(),
            level: "info".into(),
            message: text.into(),
        }
    }
    #[test]
    fn runtime_memory_errors_require_a_ready_child_and_current_request() {
        let now = Utc::now();
        let before = now - Duration::seconds(1);
        let logs = VecDeque::from([
            entry(before, "spawning server instance with name=first on port 9101"),
            entry(before, "[9101] ggml_vulkan: vk::ErrorOutOfDeviceMemory"),
            entry(before, "[9101] I srv    load_model: model loaded"),
            entry(before, "spawning server instance with name=other on port 9102"),
            entry(now, "[9102] ggml_vulkan: vk::ErrorOutOfDeviceMemory"),
            entry(now, "[9101] W unrelated error"),
        ]);
        assert!(!runtime_oom(&logs, "first", now));
        assert!(!runtime_oom(&logs, "other", now));

        let mut logs = logs;
        logs.push_back(entry(now, "[9101] llama_context: failed to allocate graph"));
        assert!(runtime_oom(&logs, "first", now));
        logs.push_back(entry(now, "[9101] vk::Queue::submit: ErrorDeviceLost"));
        assert!(!runtime_oom(&logs, "first", now));
    }

    #[test]
    fn reasons_do_not_expose_paths_or_arbitrary_subprocess_output() {
        let reason = explanation("tensor from C:\\Users\\private\\secret.gguf TYPE_Q4_0_8_8 REMOVED, use Q4_0 with runtime repacking").unwrap();
        assert!(reason.contains("standard Q4_0"));
        assert!(!reason.contains("private"));
        assert!(explanation("model failed to load /private/path api_token=secret").is_none());
        for format in ["TYPE_IQ4_NL_4_4", "TYPE_IQ4_NL_4_8", "TYPE_IQ4_NL_8_8"] {
            let reason = explanation(&format!(
                "{format} REMOVED, use IQ4_NL with runtime repacking"
            ))
            .unwrap();
            assert!(reason.contains("standard IQ4_NL"));
        }
        assert!(
            explanation("check_tensor_dims: tensor 'blk.0.weight' not found")
                .unwrap()
                .contains("missing tensors")
        );
        assert!(explanation("CUDA error: out of memory")
            .unwrap()
            .contains("reduce context"));
    }
    #[test]
    fn causes_are_scoped_to_alias_port_request_and_latest_attempt() {
        let now = Utc::now();
        let before = now - Duration::seconds(2);
        let mut logs = VecDeque::from([
            entry(
                before,
                "srv load: spawning server instance with name=one on port 9001",
            ),
            entry(before, "[9001] error: out of memory"),
            entry(
                now,
                "srv load: spawning server instance with name=two on port 9002",
            ),
            entry(now, "[9002] TYPE_Q4_0_8_8 REMOVED"),
        ]);
        assert!(model_explanation(&logs, "one", now).is_none());
        assert!(model_explanation(&logs, "two", now)
            .unwrap()
            .contains("Q4_0"));
        assert!(model_explanation(&logs, "unknown", now).is_none());
        logs.push_back(entry(
            now,
            "srv load: spawning server instance with name=two on port 9003",
        ));
        assert!(model_explanation(&logs, "two", now).is_none());
        logs.push_back(entry(now, "[9002] error: out of memory"));
        assert!(model_explanation(&logs, "two", now).is_none());
        let next_request = now + Duration::seconds(1);
        logs.push_back(entry(
            next_request,
            "[9003] error: failed to allocate 1000 bytes",
        ));
        assert!(
            model_explanation(&logs, "two", now).is_none(),
            "overlapping attempts are ambiguous"
        );
        assert!(model_explanation(&logs, "two", next_request)
            .unwrap()
            .contains("memory"));
    }
    #[test]
    fn a_retry_cannot_replace_an_earlier_requests_failure_reason() {
        let now = Utc::now();
        let after = now + Duration::seconds(1);
        let logs = VecDeque::from([
            entry(
                now - Duration::seconds(1),
                "spawning server instance with name=coder on port 9001",
            ),
            entry(now, "[9001] TYPE_Q4_0_8_8 REMOVED"),
            entry(
                after,
                "spawning server instance with name=coder on port 9002",
            ),
            entry(after, "[9002] error: out of memory"),
        ]);
        assert!(model_explanation(&logs, "coder", now).is_none());
        assert!(model_explanation(&logs, "coder", after)
            .unwrap()
            .contains("memory"));
    }
    #[test]
    fn delayed_stderr_from_an_older_child_after_a_new_spawn_is_ambiguous() {
        let now=Utc::now();
        let logs=VecDeque::from([
            entry(now-Duration::seconds(2),"spawning server instance with name=coder on port 9001"),
            entry(now+Duration::seconds(1),"spawning server instance with name=coder on port 9002"),
            entry(now+Duration::seconds(2),"[9001] TYPE_Q4_0_8_8 REMOVED"),
            entry(now+Duration::seconds(3),"[9002] error: out of memory"),
        ]);
        assert!(model_diagnosis(&logs,"coder",now).is_none(),"A delayed older pipe must not let a retry's cause explain the original response");
    }
    #[test]
    fn delayed_stderr_checks_attempts_older_than_the_immediate_predecessor() {
        let now=Utc::now();
        let logs=VecDeque::from([
            entry(now-Duration::seconds(3),"spawning server instance with name=coder on port 9001"),
            entry(now-Duration::seconds(2),"spawning server instance with name=coder on port 9002"),
            entry(now+Duration::seconds(1),"spawning server instance with name=coder on port 9003"),
            entry(now+Duration::seconds(2),"[9001] TYPE_Q4_0_8_8 REMOVED"),
            entry(now+Duration::seconds(3),"[9003] error: out of memory"),
        ]);
        assert!(model_diagnosis(&logs,"coder",now).is_none(),"Any earlier attempt emitting during this request makes the cause ambiguous");
    }
    #[test]
    fn sequential_port_reuse_before_admission_still_explains_the_current_child() {
        let now=Utc::now();
        let logs=VecDeque::from([
            entry(now-Duration::seconds(3),"spawning server instance with name=coder on port 9001"),
            entry(now-Duration::seconds(2),"[9001] TYPE_Q4_0_8_8 REMOVED"),
            entry(now-Duration::seconds(1),"spawning server instance with name=coder on port 9001"),
            entry(now+Duration::seconds(1),"[9001] error: out of memory"),
        ]);
        assert_eq!(model_diagnosis(&logs,"coder",now).unwrap().kind,"insufficient_memory");
    }
    #[test]
    fn parent_exit_only_uses_its_own_current_diagnostics() {
        let now = Utc::now();
        let mut logs = VecDeque::from([
            entry(
                now - Duration::seconds(1),
                "error while loading shared libraries: /private/old/library",
            ),
            entry(now, "[9001] error: out of memory"),
            entry(now, "got exception: out of memory"),
        ]);
        assert!(provider_explanation(&logs, now).is_none());
        logs.push_back(entry(
            now,
            "dyld: Library not loaded: /private/current/library",
        ));
        let reason = provider_explanation(&logs, now).unwrap();
        assert!(reason.contains("required library"));
        assert!(!reason.contains("private"));
    }
    #[test]
    fn a_reused_port_cannot_attribute_another_models_failure() {
        let now = Utc::now();
        let logs = VecDeque::from([
            entry(now, "spawning server instance with name=one on port 9001"),
            entry(now, "spawning server instance with name=two on port 9001"),
            entry(now, "[9001] error: out of memory"),
        ]);
        assert!(model_explanation(&logs, "one", now).is_none());
        assert!(model_explanation(&logs, "two", now).is_some());
    }
}
