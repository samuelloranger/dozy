//! The watch of one update: what is observed, its checkpoints and its verdict.

use crate::docker::{self, Container, Event};
use crate::policy::{self, Evidence, Observation, Verdict};
use crate::store::{Checkpoint, Update};
use crate::{App, notify, update};
use anyhow::Result;
use std::time::Duration;

fn stop_requested(previous: bool, events: &[Event], container_id: &str) -> bool {
    events.iter().filter(|e| e.container_id == container_id).fold(previous, |_, e| e.action != "start")
}

pub(super) async fn watch(app: &App, mut u: Update, c: Option<&Container>, events: &[Event], now: i64) -> Result<()> {
    let checkpoints = app.config().checkpoint_seconds()?;
    let grace = crate::config::duration(&app.config().interval)?.as_secs() as i64 * 2 + 60;

    if let Some(c) = c {
        u.stop_requested = stop_requested(u.stop_requested, events, &c.id);
    }
    probe(app, &mut u, c, checkpoints[0], now).await;
    let observation = observation(&u, c, grace, now);

    // A one-shot job (a migration) that ended well has nothing left to be watched.
    if observation.one_shot && observation.state == "exited" && observation.exit_code == 0 && !u.stop_requested {
        return finish_job(app, u, now).await;
    }
    if let Some(reason) = policy::failure(&observation) {
        return fail(app, u, c, reason, &checkpoints, now).await;
    }
    pass_checkpoints(app, &mut u, &observation, c, &checkpoints, grace, now)?;
    if u.next_checkpoint as usize >= checkpoints.len() {
        conclude(&mut u, &observation, checkpoints[0], now).await;
    }
    app.store.save_watch(&u)
}

/// Asks the service's HTTP probe, when it has one.
async fn probe(app: &App, u: &mut Update, c: Option<&Container>, first_checkpoint: i64, now: i64) {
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
        } else if now - u.applied_at >= first_checkpoint {
            // Failures before the first checkpoint are startup time.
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

async fn finish_job(app: &App, mut u: Update, now: i64) -> Result<()> {
        u.status = "done".into();
        u.decided_at = Some(now);
        if u.origin == "dozy" {
            update::release_hold(&u.key).await;
        }
    app.store.save_watch(&u)
}

/// Records the failure, undoes it when that is safe, and tells the owner.
async fn fail(app: &App, mut u: Update, c: Option<&Container>, reason: &str, checkpoints: &[i64], now: i64) -> Result<()> {
        u.status = "failed".into();
        u.reason = Some(reason.into());
        u.decided_at = Some(now);
        if let Some(c) = c {
            u.log_excerpt = docker::log_tail(&c.id, u.applied_at - 5).await.ok();
        }
        app.store.add_checkpoint(u.id, &checkpoint(u.next_checkpoint, now, "failed", c))?;
        app.store.save_watch(&u)?;
        // Only what Dozy applied itself can be undone, and only when no data is at stake.
        if u.origin == "dozy"
            && policy::may_roll_back(
                app.config().auto_rollback,
                update::stateful(app, &u.key),
                now - u.applied_at,
                checkpoints[0],
            )
        {
            match update::rollback_locked(app, u.id, reason, crate::store::Actor::auto()).await {
                Ok(()) => u.status = "rolled_back".into(),
                Err(e) => eprintln!("rollback of {}: {e:#}", u.key),
            }
        }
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

/// The verdict at the end of the window.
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
