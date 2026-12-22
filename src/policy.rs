//! Every safety rule, with no I/O. A verdict is never "healthy" without proof.

#[derive(Debug, Clone, Default)]
pub struct Observation {
    /// Docker state: running, restarting, exited, dead, created, paused, or "" when gone.
    pub state: String,
    pub exit_code: i64,
    /// Healthcheck status: healthy, unhealthy, starting, or "" without a healthcheck.
    pub health: String,
    /// Restarts since the container was created, i.e. since the update.
    pub restarts: i64,
    pub oom: bool,
    /// Someone asked for the stop (`docker stop`, compose, a maintenance script).
    pub stop_requested: bool,
    /// One-shot jobs end with code 0 and are not meant to restart.
    pub one_shot: bool,
    pub probe_failures_in_a_row: i64,
}

pub const RESTART_LOOP: i64 = 3;
pub const PROBE_FAILURES: i64 = 3;

/// A hard failure, visible right away.
pub fn failure(o: &Observation) -> Option<&'static str> {
    if o.stop_requested && matches!(o.state.as_str(), "exited" | "created" | "") {
        return None;
    }
    if o.oom {
        return Some("out of memory");
    }
    if o.restarts >= RESTART_LOOP {
        return Some("restart loop");
    }
    if o.health == "unhealthy" {
        return Some("healthcheck unhealthy");
    }
    if matches!(o.state.as_str(), "exited" | "dead") && !(o.one_shot && o.exit_code == 0) {
        return Some("exited on its own");
    }
    if o.probe_failures_in_a_row >= PROBE_FAILURES {
        return Some("probe failing");
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Ok,
    /// Nothing wrong was seen, but nothing proves it works either.
    Untested,
    Failed,
    Stopped,
}

pub struct Evidence {
    /// Dozy saw the update early enough to cover the whole window.
    pub watched_whole_window: bool,
    pub probe_successes: i64,
}

/// The verdict at the last checkpoint.
pub fn final_verdict(o: &Observation, e: &Evidence) -> Verdict {
    if failure(o).is_some() {
        return Verdict::Failed;
    }
    if o.state == "exited" && o.one_shot && o.exit_code == 0 {
        return Verdict::Untested;
    }
    if o.state != "running" {
        return Verdict::Stopped;
    }
    let healthcheck = o.health == "healthy";
    let probe = e.probe_successes > 0 && o.probe_failures_in_a_row == 0;
    if e.watched_whole_window && (healthcheck || probe) {
        Verdict::Ok
    } else {
        Verdict::Untested
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Observation {
        Observation { state: "running".into(), ..Default::default() }
    }
    fn whole(probe_successes: i64) -> Evidence {
        Evidence { watched_whole_window: true, probe_successes }
    }

    #[test]
    fn running_without_proof_is_not_healthy() {
        assert_eq!(final_verdict(&running(), &whole(0)), Verdict::Untested);
    }

    #[test]
    fn a_healthcheck_or_a_probe_is_proof() {
        let healthy = Observation { health: "healthy".into(), ..running() };
        assert_eq!(final_verdict(&healthy, &whole(0)), Verdict::Ok);
        assert_eq!(final_verdict(&running(), &whole(5)), Verdict::Ok);
    }

    #[test]
    fn a_late_observer_cannot_vouch_for_the_window() {
        let healthy = Observation { health: "healthy".into(), ..running() };
        let late = Evidence { watched_whole_window: false, probe_successes: 0 };
        assert_eq!(final_verdict(&healthy, &late), Verdict::Untested);
    }

    #[test]
    fn crashes_fail() {
        for o in [
            Observation { state: "restarting".into(), restarts: 3, ..Default::default() },
            Observation { state: "exited".into(), exit_code: 1, ..Default::default() },
            Observation { health: "unhealthy".into(), ..running() },
            Observation { oom: true, ..running() },
            Observation { probe_failures_in_a_row: 3, ..running() },
        ] {
            assert!(failure(&o).is_some(), "{o:?}");
            assert_eq!(final_verdict(&o, &whole(9)), Verdict::Failed);
        }
    }

    #[test]
    fn a_requested_stop_and_a_finished_job_are_not_crashes() {
        let stopped = Observation { state: "exited".into(), exit_code: 137, stop_requested: true, ..Default::default() };
        assert_eq!(failure(&stopped), None);
        assert_eq!(final_verdict(&stopped, &whole(0)), Verdict::Stopped);
        let job = Observation { state: "exited".into(), one_shot: true, ..Default::default() };
        assert_eq!(failure(&job), None);
    }
}
