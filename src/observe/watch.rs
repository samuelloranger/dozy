//! The watch of one update: what is observed, its checkpoints, its
//! post-update verification (#19) and its final verdict.

use crate::docker::{self, Container, Event};
use crate::policy::{self, Evidence, Lane, Observation, Verdict};
use crate::store::{Actor, Checkpoint, NewDecision, Update, action};
use crate::verify::{self, Facts};
use crate::{App, notify, update};
use anyhow::Result;
use std::time::Duration;

fn stop_requested(previous: bool, events: &[Event], container_id: &str) -> bool {
    events.iter().filter(|e| e.container_id == container_id).fold(previous, |_, e| e.action != "start")
}

pub(super) async fn watch(app: &App, mut u: Update, c: Option<&Container>, events: &[Event], now: i64) -> Result<()> {
    let checkpoints = app.config().checkpoint_seconds()?;
    let grace = (crate::config::duration(&app.config().interval)?.as_secs() as i64).saturating_mul(2).saturating_add(60);
    let window = app.config().verification_window_seconds();

    if let Some(c) = c {
        u.stop_requested = stop_requested(u.stop_requested, events, &c.id);
    }
    probe(app, &mut u, c, checkpoints[0].min(window), now).await;
    let observation = observation(&u, c, grace, now);

    // A one-shot job (a migration) that ended well has nothing left to be watched.
    if observation.one_shot && observation.state == "exited" && observation.exit_code == 0 && !u.stop_requested {
        return finish_job(app, u, c, &observation, now).await;
    }
    if let Some(reason) = policy::failure(&observation) {
        return fail(app, u, c, &observation, reason, now).await;
    }
    // The verification window ends before the checkpoints do (10m vs 23h by
    // default): judge then, recommend, and keep watching for the final verdict.
    // No container (a `down`, or one set to ignore) is nothing to judge yet.
    if c.is_some() && u.verification_due() && now - u.applied_at >= window {
        if verify_now(app, &mut u, c, &observation, now).await? {
            return Ok(()); // rolled back on its own; the row already says so
        }
    }
    pass_checkpoints(app, &mut u, &observation, c, &checkpoints, grace, now)?;
    if u.next_checkpoint as usize >= checkpoints.len() {
        // A window longer than the checkpoints is judged at the conclusion.
        if c.is_some() && u.verification_due() && verify_now(app, &mut u, c, &observation, now).await? {
            return Ok(());
        }
        conclude(&mut u, &observation, checkpoints[0], now).await;
    }
    app.store.save_watch(&u)
}

/// Asks the service's HTTP probe, when it has one.
async fn probe(app: &App, u: &mut Update, c: Option<&Container>, grace_seconds: i64, now: i64) {
    if let (Some(c), Some(url)) = (c, app.config().services.get(&u.key).and_then(|s| s.probe.as_ref()))
        && c.state == "running"
    {
        let answered = app
            .http
            .get(url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success() || r.status().is_redirection());
        if answered {
            u.probe_successes += 1;
            u.probe_failures = 0;
        } else if now - u.applied_at >= grace_seconds {
            // Failures before the grace are startup time.
            u.probe_failures += 1;
        }
    }
}

/// The facts the policy judges.
fn observation(u: &Update, c: Option<&Container>, grace: i64, now: i64) -> Observation {
    match c {
        Some(c) => Observation {
            state: c.state.clone(),
            exit_code: c.exit_code,
            health: c.health.clone(),
            restarts: c.restarts,
            oom: c.oom,
            stop_requested: u.stop_requested,
            one_shot: c.one_shot,
            probe_failures_in_a_row: u.probe_failures,
            never_started: c.state == "created" && now - u.applied_at > grace.max(120),
        },
        None => Observation { stop_requested: u.stop_requested, ..Default::default() },
    }
}

async fn finish_job(app: &App, mut u: Update, c: Option<&Container>, observation: &Observation, now: i64) -> Result<()> {
    // A clean one-shot exit is its own verification.
    let _ = verify_now(app, &mut u, c, observation, now).await?;
    u.status = "done".into();
    u.decided_at = Some(now);
    if u.origin == "dozy" {
        update::release_hold(&u.key).await;
    }
    app.store.save_watch(&u)
}

/// Judges the verification window, stores the verdict with its evidence,
/// journals it, and — only under the explicit per-service opt-in and every
/// other guard — rolls back on its own. Returns true when it rolled back.
/// Degraded and failed verdicts are notified here unless the caller does it
/// (the hard-failure path sends the richer failure message itself).
async fn verify_now(
    app: &App,
    u: &mut Update,
    c: Option<&Container>,
    observation: &Observation,
    now: i64,
) -> Result<bool> {
    let config = app.config();
    let checks = config.verification_checks();
    let (log_errors, samples) = match (checks.logs, c) {
        (true, Some(c)) => match docker::log_since(&c.id, u.applied_at - 5, 500).await {
            Ok(text) => {
                let (count, samples) = verify::count_log_errors(&text);
                (Some(count), samples)
            }
            Err(e) => {
                eprintln!("verification logs of {}: {e:#}", u.key);
                (None, Vec::new())
            }
        },
        _ => (None, Vec::new()),
    };
    let facts = Facts {
        observation: observation.clone(),
        probe_configured: config.services.get(&u.key).is_some_and(|s| s.probe.is_some()),
        probe_successes: u.probe_successes,
        log_errors,
        log_error_threshold: config.verification_log_errors,
    };
    let assessment = verify::assess(&facts, &checks);
    let changed = u.verify_verdict.as_deref() != Some(assessment.verdict.as_str());
    u.verify_verdict = Some(assessment.verdict.as_str().into());
    u.verify_reason = Some(assessment.reason.clone());
    u.verify_evidence = assessment.evidence.clone();
    u.verify_at = Some(now);
    u.verify_log_errors = log_errors;
    u.verify_window_seconds = Some(config.verification_window_seconds());
    u.verify_recommend_rollback = assessment.recommend_rollback;
    if assessment.verdict != verify::Verdict::Healthy
        && u.log_excerpt.as_deref().is_none_or(|l| l.is_empty())
        && !samples.is_empty()
    {
        u.log_excerpt = Some(samples.join("\n"));
    }
    app.store.save_verification(u)?;
    if changed {
        let entry = NewDecision::new(action::VERIFICATION, Actor::system())
            .update(u.id, &u.key)
            .reason(format!("verification {}: {}", assessment.verdict.as_str(), assessment.reason));
        if let Err(e) = app.store.record_decision(&entry) {
            eprintln!("decisions audit: {e:#}");
        }
    }

    // Automatic rollback: master switch AND this service's explicit opt-in
    // (default off), stateless only, never-lane/ignored excluded, only what
    // Dozy applied itself, only on a proven signal, only inside the window.
    let interval = crate::config::duration(&config.interval).map_or(30, |d| d.as_secs() as i64);
    let excluded = c.is_some_and(|c| c.opted_out)
        || config.services.get(&u.key).is_some_and(|s| s.ignore)
        || config.services.get(&u.key).and_then(|s| s.lane).unwrap_or(config.default_lane) == Lane::Never;
    let eligible = verify::may_auto_roll_back(&verify::AutoRollback {
        master_enabled: config.auto_rollback,
        service_opt_in: config.services.get(&u.key).is_some_and(|s| s.auto_rollback),
        stateful: update::stateful(app, &u.key),
        excluded_lane: excluded,
        applied_by_dozy: u.origin == "dozy",
        verdict_allows: assessment.allows_auto_rollback,
        seconds_since_apply: now - u.applied_at,
        window_seconds: verify::auto_rollback_deadline(config.verification_window_seconds(), interval, &assessment.reason),
    });
    if eligible {
        // The rollback path only accepts a decided update; a degraded one is
        // still watching, which it also accepts.
        match update::rollback_locked(app, u.id, &assessment.reason, Actor::auto()).await {
            Ok(()) => {
                u.status = "rolled_back".into();
                if assessment.verdict == verify::Verdict::Degraded {
                    if let Err(e) = notify::verification(app, u).await {
                        eprintln!("notification failed: {e:#}");
                    }
                }
                return Ok(true);
            }
            Err(e) => eprintln!("rollback of {}: {e:#}", u.key),
        }
    }
    if changed && assessment.verdict == verify::Verdict::Degraded {
        if let Err(e) = notify::verification(app, u).await {
            eprintln!("notification failed: {e:#}");
        }
    }
    Ok(false)
}

/// Records the failure, verifies it, undoes it when that is safe, and tells the owner.
async fn fail(
    app: &App,
    mut u: Update,
    c: Option<&Container>,
    observation: &Observation,
    reason: &str,
    now: i64,
) -> Result<()> {
    u.status = "failed".into();
    u.reason = Some(reason.into());
    u.decided_at = Some(now);
    if let Some(c) = c {
        u.log_excerpt = docker::log_tail(&c.id, u.applied_at - 5).await.ok();
    }
    app.store.add_checkpoint(u.id, &checkpoint(u.next_checkpoint, now, "failed", c))?;
    app.store.save_watch(&u)?;
    // The hard failure is the verification verdict, with its log evidence.
    // Auto-rollback inside follows the opt-in guards; without them the
    // recommendation stands on Home and in this notification.
    let _ = verify_now(app, &mut u, c, observation, now).await?;
    if let Err(e) = notify::failure(app, &u).await {
        eprintln!("notification failed: {e:#}");
    }
    Ok(())
}

/// Writes every checkpoint whose time has come; returns the next one to wait for.
fn pass_checkpoints(
    app: &App,
    u: &mut Update,
    observation: &Observation,
    c: Option<&Container>,
    checkpoints: &[i64],
    grace: i64,
    now: i64,
) -> Result<()> {
    while let Some(&offset) = checkpoints.get(u.next_checkpoint as usize) {
        let due = u.applied_at + offset;
        if now < due {
            break;
        }
        let proof = observation.health == "healthy" || (u.probe_successes > 0 && u.probe_failures == 0);
        let result = if now - due > grace {
            "unmeasured"
        } else if observation.state != "running" {
            "stopped"
        } else if proof {
            "passed"
        } else {
            "nothing_wrong"
        };
        let measured = (result != "unmeasured").then_some(c).flatten();
        app.store.add_checkpoint(u.id, &checkpoint(u.next_checkpoint, due, result, measured))?;
        u.next_checkpoint += 1;
    }
    Ok(())
}

/// The final verdict at the last checkpoint. The verification verdict from
/// the short window stays on the row either way.
async fn conclude(u: &mut Update, observation: &Observation, first_checkpoint: i64, now: i64) {
    let evidence = Evidence {
        watched_whole_window: u.detected_at - u.applied_at <= first_checkpoint,
        probe_successes: u.probe_successes,
    };
    u.status = match policy::final_verdict(observation, &evidence) {
        Verdict::Ok => "ok",
        Verdict::Untested => "untested",
        Verdict::Failed => "failed",
        Verdict::Stopped => "stopped",
    }
    .into();
    if u.status == "untested" && !evidence.watched_whole_window {
        u.reason = Some("seen late".into());
    }
    u.decided_at = Some(now);
    if u.origin == "dozy" && u.status != "failed" {
        update::release_hold(&u.key).await;
    }
}

fn checkpoint(position: i64, at: i64, result: &str, c: Option<&Container>) -> Checkpoint {
    Checkpoint {
        position,
        at,
        result: result.into(),
        restarts: c.map(|c| c.restarts),
        health: c.map(|c| c.health.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_event_tells_whether_a_stop_was_requested() {
        let event = |action: &str| Event { container_id: "a".into(), action: action.into() };
        assert!(stop_requested(false, &[event("kill"), event("stop")], "a"));
        assert!(!stop_requested(false, &[event("kill"), event("stop"), event("start")], "a"));
        assert!(stop_requested(true, &[], "a"));
        assert!(!stop_requested(false, &[event("kill")], "other"));
    }
}
