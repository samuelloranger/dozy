//! Every safety rule, with no I/O. A verdict is never "healthy" without proof.

use crate::risk::Level;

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
    /// Still only `created` well after the update: it was never started.
    pub never_started: bool,
}

pub const RESTART_LOOP: i64 = 3;
pub const PROBE_FAILURES: i64 = 3;

/// A hard failure, visible right away.
pub fn failure(o: &Observation) -> Option<&'static str> {
    if o.stop_requested && matches!(o.state.as_str(), "exited" | "created" | "") {
        return None;
    }
    if o.never_started {
        return Some("never started");
    }
    // Docker labels a finished job "unhealthy" once it has exited: its exit code is what counts.
    if o.one_shot && o.state == "exited" && o.exit_code == 0 {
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

/// What Dozy may do with a new image of a service.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    /// Apply, then watch.
    Auto,
    /// Wait for the owner.
    #[default]
    Ask,
    /// Never touch it.
    Never,
}

/// What an update whose risk is unknown (no notes to analyze) does on the
/// auto lane. The default holds only services with data.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnknownRisk {
    /// Always wait for the owner.
    Ask,
    /// Wait only when the service has data (a backup is configured).
    #[default]
    Stateful,
    /// Show it, never hold for this alone.
    Never,
}

impl UnknownRisk {
    pub fn as_str(self) -> &'static str {
        match self {
            UnknownRisk::Ask => "ask",
            UnknownRisk::Stateful => "stateful",
            UnknownRisk::Never => "never",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    pub floor: Lane,
    pub from_version: Option<&'a str>,
    pub to_version: Option<&'a str>,
    /// The summarizer's opinion. It can only make Dozy more careful.
    pub risk: Option<&'a str>,
    /// A summarizer is configured but did not answer.
    pub summary_failed: bool,
    pub stateful: bool,
    pub backup_fresh: bool,
    /// The image has been around for at least the chosen delay.
    pub mature: bool,
    /// Deterministic notes score (#17), `None` when unknown. It only adds a
    /// hold; it never authorizes what the lane, backup or age would refuse.
    pub risk_score: Option<i64>,
    pub risk_level: Option<Level>,
    /// Hold at or above this score (Settings, default 60).
    pub risk_threshold: i64,
    pub unknown_risk: UnknownRisk,
}

impl Default for Candidate<'_> {
    fn default() -> Self {
        Candidate {
            floor: Lane::default(),
            from_version: None,
            to_version: None,
            risk: None,
            summary_failed: false,
            stateful: false,
            backup_fresh: false,
            mature: false,
            risk_score: None,
            risk_level: None,
            risk_threshold: 60,
            unknown_risk: UnknownRisk::default(),
        }
    }
}

/// The score guard: a known score at or above the threshold.
fn risk_holds(c: &Candidate) -> bool {
    score_holds(c.risk_score, c.risk_threshold)
}

pub fn score_holds(score: Option<i64>, threshold: i64) -> bool {
    score.is_some_and(|score| score >= threshold)
}

/// The unknown guard, per the owner's setting.
fn unknown_holds(c: &Candidate) -> bool {
    c.risk_level == Some(Level::Unknown)
        && match c.unknown_risk {
            UnknownRisk::Ask => true,
            UnknownRisk::Stateful => c.stateful,
            UnknownRisk::Never => false,
        }
}

/// `Ok(())` means apply now; otherwise the reason to wait for the owner.
pub fn may_apply(c: &Candidate) -> Result<(), &'static str> {
    if c.floor != Lane::Auto {
        return Err("approval required");
    }
    if major_bump(c.from_version, c.to_version) {
        return Err("major version");
    }
    if c.risk == Some("high") {
        return Err("breaking changes");
    }
    if risk_holds(c) {
        return Err("risk score");
    }
    if c.stateful && !c.backup_fresh {
        return Err("no fresh backup");
    }
    if unknown_holds(c) {
        return Err("unknown risk");
    }
    if c.stateful && c.summary_failed {
        return Err("no summary");
    }
    if !c.mature {
        return Err("maturing");
    }
    Ok(())
}

/// Every guard a human crosses by applying now, for the force dialog and the
/// audit trail. Approval itself is the normal pending flow, and a stale
/// backup is a hard stop, so neither is listed here.
pub fn overridden_guards(c: &Candidate) -> Vec<&'static str> {
    let mut guards = Vec::new();
    if major_bump(c.from_version, c.to_version) { guards.push("major version"); }
    if c.risk == Some("high") { guards.push("breaking changes"); }
    // The summarizer's "high" already raised the score: one signal, one guard.
    if risk_holds(c) && c.risk != Some("high") { guards.push("risk score"); }
    if unknown_holds(c) { guards.push("unknown risk"); }
    if c.stateful && c.summary_failed { guards.push("no summary"); }
    if !c.mature { guards.push("maturing"); }
    guards
}

/// `1.4.2 -> 2.0.0`. Versions that are not numbers, or dates, say nothing.
pub fn major_bump(from: Option<&str>, to: Option<&str>) -> bool {
    let major = |v: &str| {
        let bare = v.strip_prefix('v').unwrap_or(v);
        let (first, rest) = bare.split_once('.')?;
        (!rest.is_empty()).then(|| first.parse::<u64>().ok()).flatten().filter(|n| *n < 1000)
    };
    match (from.and_then(major), to.and_then(major)) {
        (Some(a), Some(b)) => b > a,
        _ => false,
    }
}

/// Going back is automatic only when it cannot lose data: a stateless service that broke right away.
pub fn may_roll_back(enabled: bool, stateful: bool, seconds_since_apply: i64, first_checkpoint: i64) -> bool {
    enabled && !stateful && seconds_since_apply <= first_checkpoint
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

    fn candidate() -> Candidate<'static> {
        Candidate {
            floor: Lane::Auto, from_version: Some("1.2.0"), to_version: Some("1.3.0"), mature: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_a_quiet_update_on_the_auto_lane_is_applied() {
        assert_eq!(may_apply(&candidate()), Ok(()));
        assert!(may_apply(&Candidate { floor: Lane::Ask, ..candidate() }).is_err());
        assert!(may_apply(&Candidate { floor: Lane::Never, ..candidate() }).is_err());
        assert_eq!(may_apply(&Candidate { to_version: Some("2.0.0"), ..candidate() }), Err("major version"));
        assert_eq!(may_apply(&Candidate { risk: Some("high"), ..candidate() }), Err("breaking changes"));
        assert_eq!(may_apply(&Candidate { stateful: true, ..candidate() }), Err("no fresh backup"));
        let unsummarized = Candidate { stateful: true, backup_fresh: true, summary_failed: true, ..candidate() };
        assert_eq!(may_apply(&unsummarized), Err("no summary"));
        assert_eq!(may_apply(&Candidate { mature: false, ..candidate() }), Err("maturing"));
        let crossed = Candidate { to_version: Some("2.0.0"), risk: Some("high"), mature: false, ..candidate() };
        assert_eq!(overridden_guards(&crossed), ["major version", "breaking changes", "maturing"]);
        assert!(overridden_guards(&candidate()).is_empty());
    }

    #[test]
    fn the_risk_score_holds_at_the_threshold_and_never_authorizes() {
        let scored = |score| Candidate { risk_score: Some(score), risk_level: Some(Level::Medium), ..candidate() };
        assert_eq!(may_apply(&scored(59)), Ok(()));
        assert_eq!(may_apply(&scored(60)), Err("risk score"));
        assert_eq!(overridden_guards(&scored(90)), ["risk score"]);
        // A low score changes nothing for the other guards.
        assert!(may_apply(&Candidate { floor: Lane::Never, ..scored(0) }).is_err());
        assert_eq!(may_apply(&Candidate { stateful: true, ..scored(0) }), Err("no fresh backup"));
        assert_eq!(may_apply(&Candidate { mature: false, ..scored(0) }), Err("maturing"));
        // The threshold is the owner's: raising it lets a medium score pass.
        assert_eq!(may_apply(&Candidate { risk_threshold: 95, ..scored(90) }), Ok(()));
    }

    #[test]
    fn unknown_risk_follows_its_setting() {
        let unknown = Candidate { risk_level: Some(Level::Unknown), ..candidate() };
        // Default: stateless passes, stateful (with a fresh backup) waits.
        assert_eq!(may_apply(&unknown), Ok(()));
        let stateful = Candidate { stateful: true, backup_fresh: true, ..unknown };
        assert_eq!(may_apply(&stateful), Err("unknown risk"));
        assert_eq!(overridden_guards(&stateful), ["unknown risk"]);
        assert_eq!(may_apply(&Candidate { unknown_risk: UnknownRisk::Ask, ..unknown }), Err("unknown risk"));
        assert_eq!(may_apply(&Candidate { unknown_risk: UnknownRisk::Never, ..stateful }), Ok(()));
        // No fresh backup stays the reason (and the hard stop) for stateful.
        assert_eq!(may_apply(&Candidate { backup_fresh: false, ..stateful }), Err("no fresh backup"));
    }

    #[test]
    fn major_versions() {
        assert!(major_bump(Some("v3.4.0"), Some("v4.0.0")));
        assert!(!major_bump(Some("3.4.0"), Some("3.5.0")));
        assert!(!major_bump(Some("2026.12.1"), Some("2027.1.0")));
        assert!(!major_bump(Some("main"), Some("main")));
        assert!(!major_bump(None, Some("2.0")));
    }

    #[test]
    fn data_is_never_rolled_back_alone() {
        assert!(may_roll_back(true, false, 60, 600));
        assert!(!may_roll_back(true, true, 60, 600));
        assert!(!may_roll_back(true, false, 601, 600));
        assert!(!may_roll_back(false, false, 60, 600));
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
            Observation { state: "created".into(), never_started: true, ..Default::default() },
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
        assert_eq!(failure(&Observation { health: "unhealthy".into(), ..job.clone() }), None);
        assert!(failure(&Observation { exit_code: 1, ..job }).is_some());
    }
}
