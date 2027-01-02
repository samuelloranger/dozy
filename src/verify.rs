//! Post-update verification (#19): a short, deterministic window after an
//! apply. The verdict comes only from observed facts — container state and
//! health, restart count, the HTTP probe when configured, and error lines in
//! recent logs. The summarizer has no part in it: it can neither soften a
//! degraded/failed verdict nor hide one.
//!
//! The verdict is stored on the update row (verdict, reason code, evidence
//! codes, log-error count, window) so the learning loop (#16) can read it
//! back per service without re-deriving anything.

use crate::policy::{self, Observation};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Healthy,
    Degraded,
    Failed,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Healthy => "healthy",
            Verdict::Degraded => "degraded",
            Verdict::Failed => "failed",
        }
    }
}

/// Which checks the owner left on in Settings. Turning a check off only
/// removes its degraded signal: the hard-failure policy is never weakened.
#[derive(Debug, Clone, Copy)]
pub struct Checks {
    pub health: bool,
    pub restarts: bool,
    pub probe: bool,
    pub logs: bool,
}

impl Default for Checks {
    fn default() -> Self {
        Checks { health: true, restarts: true, probe: true, logs: true }
    }
}

/// The facts one verification judges.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub observation: Observation,
    pub probe_configured: bool,
    pub probe_successes: i64,
    /// Error lines counted in recent logs; `None` when logs were not read
    /// (check off, container gone, or Docker refused).
    pub log_errors: Option<i64>,
    /// Error lines at or above this count in the window are a spike.
    pub log_error_threshold: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    pub verdict: Verdict,
    /// Stable reason code; the page and notifications translate it.
    pub reason: String,
    /// Stable evidence codes (`health:healthy`, `restarts:2`, …), stored
    /// as JSON on the update for the page and for #16.
    pub evidence: Vec<String>,
    /// Degraded/failed with a concrete signal recommends a rollback.
    /// A requested stop does not.
    pub recommend_rollback: bool,
    /// The signal is strong enough to act on without the owner: a hard failure,
    /// a restart, or a container that stopped by itself. The rest only recommends.
    pub allows_auto_rollback: bool,
}

fn evidence(f: &Facts) -> Vec<String> {
    let o = &f.observation;
    let mut out = vec![
        format!("state:{}", if o.state.is_empty() { "gone" } else { &o.state }),
        format!("health:{}", if o.health.is_empty() { "none" } else { &o.health }),
        format!("restarts:{}", o.restarts),
    ];
    if o.oom {
        out.push("oom:true".into());
    }
    if f.probe_configured {
        out.push(format!("probe:successes:{}", f.probe_successes));
        out.push(format!("probe:failures:{}", o.probe_failures_in_a_row));
    } else {
        out.push("probe:none".into());
    }
    match f.log_errors {
        Some(n) => out.push(format!("logs:errors:{n}")),
        None => out.push("logs:unchecked".into()),
    }
    let proof = if o.health == "healthy" {
        "healthcheck"
    } else if f.probe_successes > 0 && o.probe_failures_in_a_row == 0 {
        "probe"
    } else {
        "none"
    };
    out.push(format!("proof:{proof}"));
    out
}

/// The deterministic verdict at the end of the window, or the moment a hard
/// failure is seen inside it.
pub fn assess(f: &Facts, checks: &Checks) -> Assessment {
    let o = &f.observation;
    let evidence = evidence(f);
    let done = |verdict, reason: &str, recommend_rollback| Assessment {
        verdict,
        reason: reason.to_string(),
        evidence: evidence.clone(),
        recommend_rollback,
        allows_auto_rollback: recommend_rollback,
    };

    // A finished one-shot job verified itself by exiting cleanly.
    if o.one_shot && o.state == "exited" && o.exit_code == 0 && !o.stop_requested {
        return done(Verdict::Healthy, "one-shot job finished", false);
    }
    // Hard failures fail the verification at once, whatever checks are off.
    if let Some(reason) = policy::failure(o) {
        return done(Verdict::Failed, reason, true);
    }
    if o.state != "running" {
        if o.stop_requested || o.state == "paused" {
            // Someone stopped or paused it on purpose: degraded, but no rollback push.
            return done(Verdict::Degraded, "stopped", false);
        }
        return done(Verdict::Degraded, "not running", true);
    }

    // Concrete degraded signals, in the order they are named as the reason.
    let mut signals: Vec<&str> = Vec::new();
    if checks.health && o.health == "starting" {
        signals.push("healthcheck starting");
    }
    if checks.restarts && o.restarts > 0 {
        signals.push("restarted");
    }
    if checks.probe && f.probe_configured && (o.probe_failures_in_a_row > 0 || f.probe_successes == 0) {
        signals.push("probe not answering");
    }
    if checks.logs && f.log_errors.is_some_and(|n| n >= f.log_error_threshold.max(1)) {
        signals.push("log errors");
    }
    if let Some(reason) = signals.first() {
        // A slow start, a noisy log or a missed probe is not proof that the new
        // version is broken; a probe that stays down becomes a hard failure.
        let proven = signals.contains(&"restarted");
        return Assessment { allows_auto_rollback: proven, ..done(Verdict::Degraded, reason, true) };
    }
    done(Verdict::Healthy, "verified", false)
}

/// Seconds after the apply during which verification may still act on its own:
/// the window plus the cycle that lands on its edge. A probe is only counted
/// from the window on, so its streak of failures needs that many cycles more.
pub fn auto_rollback_deadline(window: i64, interval: i64, reason: &str) -> i64 {
    let cycles = if reason == "probe failing" { policy::PROBE_FAILURES + 1 } else { 2 };
    window + interval * cycles + 60
}

/// Whether verification may roll back on its own. Every condition must hold:
/// the master switch, this service's explicit opt-in (default off), a
/// stateless service, a lane that is not `never`/ignored, an update Dozy
/// itself applied, a verdict strong enough to act on, and the window still open.
/// Auth, the fresh-backup hard stop and the never lane are untouched.
#[derive(Debug, Clone, Copy, Default)]
pub struct AutoRollback {
    pub master_enabled: bool,
    pub service_opt_in: bool,
    pub stateful: bool,
    pub excluded_lane: bool,
    pub applied_by_dozy: bool,
    pub verdict_allows: bool,
    pub seconds_since_apply: i64,
    pub window_seconds: i64,
}

pub fn may_auto_roll_back(a: &AutoRollback) -> bool {
    a.master_enabled
        && a.service_opt_in
        && !a.stateful
        && !a.excluded_lane
        && a.applied_by_dozy
        && a.verdict_allows
        && a.seconds_since_apply <= a.window_seconds
}

const ERROR_MARKERS: [&str; 8] = [
    "error", "fatal", "panic", "exception", "traceback", "segfault", "oomkilled", "level=error",
];

/// Counts error-looking lines in recent logs and keeps a few as evidence.
/// Deliberately simple and deterministic: a spike is a count, not a model.
// shortcut: substring match, so `errors=1` or `/api/errors` count too; that is
// why a spike only recommends. Tighten if log-only verdicts prove noisy.
pub fn count_log_errors(text: &str) -> (i64, Vec<String>) {
    let mut count = 0i64;
    let mut samples = Vec::new();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        // Healthy lines that merely mention errors: a zero count in any of
        // its spellings, or an explicit absence. Counting these would
        // degrade every service that reports its own clean bill of health.
        let healthy = lower.contains("no error")
            || lower.contains("without error")
            || lower.contains("error-free")
            || lower.contains("error free")
            || zero_errors_before(&lower)
            || zero_count(&lower, "errors")
            || zero_count(&lower, "error_count");
        if healthy {
            continue;
        }
        if ERROR_MARKERS.iter().any(|marker| lower.contains(marker)) {
            count += 1;
            if samples.len() < 5 {
                samples.push(line.chars().take(200).collect());
            }
        }
    }
    (count, samples)
}

/// Matches `0 errors` as a zero count, not the tail of `10 errors`.
fn zero_errors_before(lower: &str) -> bool {
    let needle = "0 errors";
    let mut rest = lower;
    while let Some(at) = rest.find(needle) {
        if at == 0 || !rest.as_bytes()[at - 1].is_ascii_digit() {
            return true;
        }
        rest = &rest[at + needle.len()..];
    }
    false
}

/// True when `key=0` or `key: 0` appears, ignoring whitespace and quotes so
/// JSON (`"errors": 0`) and spaced (`errors = 0`) spellings count too.
fn zero_count(line: &str, key: &str) -> bool {
    let compact: String = line
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '"')
        .collect();
    for sep in ['=', ':'] {
        let needle = format!("{key}{sep}0");
        let mut rest = compact.as_str();
        while let Some(at) = rest.find(&needle) {
            let after = &rest[at + needle.len()..];
            if after.as_bytes().first().is_none_or(|b| !b.is_ascii_digit()) {
                return true;
            }
            rest = after;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Facts {
        Facts {
            observation: Observation { state: "running".into(), health: "healthy".into(), ..Default::default() },
            log_errors: Some(0),
            log_error_threshold: 10,
            ..Default::default()
        }
    }

    #[test]
    fn a_quiet_healthy_service_is_verified() {
        let a = assess(&running(), &Checks::default());
        assert_eq!(a.verdict, Verdict::Healthy);
        assert_eq!(a.reason, "verified");
        assert!(!a.recommend_rollback);
        assert!(a.evidence.iter().any(|e| e == "proof:healthcheck"));
    }

    #[test]
    fn a_crash_loop_fails_inside_the_window_with_evidence() {
        let facts = Facts {
            observation: Observation { state: "restarting".into(), restarts: 4, ..Default::default() },
            log_errors: Some(37),
            ..running()
        };
        let a = assess(&facts, &Checks::default());
        assert_eq!(a.verdict, Verdict::Failed);
        assert_eq!(a.reason, "restart loop");
        assert!(a.recommend_rollback);
        assert!(a.evidence.iter().any(|e| e == "restarts:4"));
        assert!(a.evidence.iter().any(|e| e == "logs:errors:37"));
    }

    #[test]
    fn degraded_signals_recommend_a_rollback() {
        // One restart is not a loop, but it is not quiet either.
        let restarted = Facts {
            observation: Observation { restarts: 1, ..running().observation },
            ..running()
        };
        let a = assess(&restarted, &Checks::default());
        assert_eq!((a.verdict, a.reason.as_str(), a.recommend_rollback), (Verdict::Degraded, "restarted", true));

        // A log-error spike degrades an otherwise healthy service.
        let noisy = Facts { log_errors: Some(12), ..running() };
        let a = assess(&noisy, &Checks::default());
        assert_eq!((a.verdict, a.reason.as_str()), (Verdict::Degraded, "log errors"));

        // Below the threshold, and with the log check off, it stays healthy.
        assert_eq!(assess(&Facts { log_errors: Some(9), ..running() }, &Checks::default()).verdict, Verdict::Healthy);
        let off = Checks { logs: false, ..Checks::default() };
        assert_eq!(assess(&noisy, &off).verdict, Verdict::Healthy);

        // A probe that never answered degrades; one that answered verifies.
        let probe = Facts { probe_configured: true, ..running() };
        assert_eq!(assess(&probe, &Checks::default()).reason, "probe not answering");
        let answered = Facts { probe_successes: 3, ..probe };
        assert_eq!(assess(&answered, &Checks::default()).verdict, Verdict::Healthy);
    }

    #[test]
    fn one_missed_probe_or_a_pause_never_rolls_back_alone() {
        let missed = Facts {
            observation: Observation { probe_failures_in_a_row: 1, ..running().observation },
            probe_configured: true,
            probe_successes: 19,
            ..running()
        };
        let a = assess(&missed, &Checks::default());
        assert_eq!((a.reason.as_str(), a.allows_auto_rollback), ("probe not answering", false));
        // A probe that stays down is a hard failure, which does act.
        let down = Facts {
            observation: Observation { probe_failures_in_a_row: policy::PROBE_FAILURES, ..missed.observation.clone() },
            ..missed
        };
        assert!(assess(&down, &Checks::default()).allows_auto_rollback);
        let paused = Facts {
            observation: Observation { state: "paused".into(), ..running().observation },
            ..running()
        };
        assert!(!assess(&paused, &Checks::default()).allows_auto_rollback);
    }

    #[test]
    fn a_noisy_log_or_a_slow_start_recommends_but_never_acts_alone() {
        let noisy = Facts { log_errors: Some(50), ..running() };
        let starting = Facts {
            observation: Observation { health: "starting".into(), ..running().observation },
            ..running()
        };
        for facts in [&noisy, &starting] {
            let a = assess(facts, &Checks::default());
            assert!(a.recommend_rollback && !a.allows_auto_rollback, "{}", a.reason);
        }
        // Next to a real signal, the same noise does not hold the rollback back.
        let restarted = Facts { observation: Observation { restarts: 1, ..starting.observation }, ..noisy };
        assert!(assess(&restarted, &Checks::default()).allows_auto_rollback);
    }

    #[test]
    fn hard_failures_ignore_the_check_toggles_and_a_requested_stop_does_not_push() {
        let unhealthy = Facts {
            observation: Observation { health: "unhealthy".into(), ..running().observation },
            ..running()
        };
        let all_off = Checks { health: false, restarts: false, probe: false, logs: false };
        assert_eq!(assess(&unhealthy, &all_off).verdict, Verdict::Failed);

        let stopped = Facts {
            observation: Observation { state: "exited".into(), exit_code: 137, stop_requested: true, ..Default::default() },
            ..running()
        };
        let a = assess(&stopped, &Checks::default());
        assert_eq!(a.verdict, Verdict::Degraded);
        assert!(!a.recommend_rollback);
    }

    #[test]
    fn a_probe_that_never_answers_can_still_be_acted_on() {
        // Slow cycles: judged late in the window's last cycle, failing for good two cycles on.
        let (window, interval) = (600, 300);
        let third_failure = window + (interval - 1) + 2 * interval;
        assert!(third_failure <= auto_rollback_deadline(window, interval, "probe failing"));
        // Every other reason stays close to the window.
        assert_eq!(auto_rollback_deadline(window, interval, "restart loop"), window + 2 * interval + 60);
    }

    #[test]
    fn auto_rollback_needs_the_explicit_per_service_opt_in() {
        let allowed = AutoRollback {
            master_enabled: true,
            service_opt_in: true,
            applied_by_dozy: true,
            verdict_allows: true,
            seconds_since_apply: 120,
            window_seconds: 600,
            ..Default::default()
        };
        assert!(may_auto_roll_back(&allowed));
        // Never without the opt-in, even with everything else in place.
        assert!(!may_auto_roll_back(&AutoRollback { service_opt_in: false, ..allowed }));
        assert!(!may_auto_roll_back(&AutoRollback { master_enabled: false, ..allowed }));
        // Stateful data and the never lane are hard stops, opt-in or not.
        assert!(!may_auto_roll_back(&AutoRollback { stateful: true, ..allowed }));
        assert!(!may_auto_roll_back(&AutoRollback { excluded_lane: true, ..allowed }));
        // Only what Dozy applied, only on a recommendation, only in-window.
        assert!(!may_auto_roll_back(&AutoRollback { applied_by_dozy: false, ..allowed }));
        assert!(!may_auto_roll_back(&AutoRollback { verdict_allows: false, ..allowed }));
        assert!(!may_auto_roll_back(&AutoRollback { seconds_since_apply: 601, ..allowed }));
    }

    #[test]
    fn log_errors_are_counted_with_samples() {
        let text = "starting\nERROR: connection refused\nlevel=error msg=boom\n0 errors in the last check\nall good, no errors\npanic: nil map\n";
        let (count, samples) = count_log_errors(text);
        assert_eq!(count, 3);
        assert_eq!(samples.len(), 3);
        assert!(samples[0].contains("connection refused"));
        // A service reporting its own zero error count stays clean.
        let clean = "health ok errors=0\nerrors:0\nerror_count: 0\nerror_count:0\nerrors = 0\n{\"errors\": 0}\nfinished without errors\nerror-free startup\n";
        assert_eq!(count_log_errors(clean).0, 0);
        // Zero counts embedded in a non-zero number or count still count as errors.
        assert_eq!(count_log_errors("ERROR: 10 errors while loading").0, 1);
        assert_eq!(count_log_errors("error level high errors:10").0, 1);
    }
}
