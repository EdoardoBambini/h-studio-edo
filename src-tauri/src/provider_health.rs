use std::time::{Duration, Instant};

const STARTUP_GRACE: Duration = Duration::from_secs(60);

/// The API gateway can listen before its inference backend is ready. A failed
/// probe during that startup is a pending state, not an application failure.
#[derive(Default)]
pub(crate) struct HealthProbe {
    instance: Option<Instant>,
    was_ready: bool,
}

impl HealthProbe {
    pub(crate) fn observe(
        &mut self,
        started: Option<Instant>,
        response: Result<u16, String>,
        transitioning: bool,
    ) -> Option<String> {
        // Tray and dashboard probes run independently. A slow response from an
        // older process must not reset the readiness of its replacement.
        if self
            .instance
            .is_some_and(|current| started.is_none_or(|candidate| candidate < current))
        {
            return None;
        }
        if self.instance != started {
            self.instance = started;
            self.was_ready = false;
        }
        if response
            .as_ref()
            .is_ok_and(|status| (200..300).contains(status))
        {
            self.was_ready = true;
            return None;
        }
        let transient = response
            .as_ref()
            .map_or(true, |status| matches!(status, 502 | 503));
        let starting =
            !self.was_ready && started.is_some_and(|time| time.elapsed() < STARTUP_GRACE);
        if transient && (transitioning || starting) {
            return None;
        }
        Some(match response {
            Ok(status) => format!("Provider returned HTTP {status}."),
            Err(error) => format!("Cannot reach the provider: {error}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_gateway_and_connection_probes_are_pending_until_ready() {
        let mut probe = HealthProbe::default();
        let started = Some(Instant::now());
        for response in [Ok(502), Ok(503), Err("connection refused".into())] {
            assert_eq!(probe.observe(started, response, false), None);
        }
        assert_eq!(probe.observe(started, Ok(200), false), None);
        assert!(probe
            .observe(started, Ok(502), false)
            .unwrap()
            .contains("502"));
    }

    #[test]
    fn persistent_startup_failures_and_unexpected_responses_remain_errors() {
        let mut probe = HealthProbe::default();
        let expired = Some(Instant::now() - STARTUP_GRACE);
        assert!(probe.observe(expired, Ok(502), false).is_some());
        assert!(probe
            .observe(expired, Err("timed out".into()), false)
            .is_some());
        assert!(probe
            .observe(Some(Instant::now()), Ok(401), false)
            .is_some());
    }

    #[test]
    fn intentional_reconfiguration_and_a_new_instance_can_start_again() {
        let mut probe = HealthProbe::default();
        let started = Some(Instant::now() - STARTUP_GRACE);
        assert_eq!(probe.observe(started, Ok(200), false), None);
        assert_eq!(probe.observe(started, Ok(503), true), None);
        assert!(probe.observe(started, Ok(503), false).is_some());
        assert_eq!(probe.observe(Some(Instant::now()), Ok(502), false), None);
    }

    #[test]
    fn late_probe_does_not_reset_the_new_instances_readiness() {
        let mut probe = HealthProbe::default();
        let previous = Some(Instant::now() - Duration::from_secs(5));
        let current = Some(Instant::now());
        assert_eq!(probe.observe(previous, Ok(200), false), None);
        assert_eq!(probe.observe(current, Ok(200), false), None);
        assert_eq!(probe.observe(previous, Ok(502), false), None);
        assert!(probe.observe(current, Ok(502), false).is_some());
    }
}
