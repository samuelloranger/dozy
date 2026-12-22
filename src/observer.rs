//! One cycle: see what changed, watch what is under watch, decide. Docker is only read.

use crate::docker::{self, Container, Event};
use crate::policy::{self, Evidence, Observation, Verdict};
use crate::store::{Checkpoint, Update};
use crate::{App, notify, updater};
use anyhow::Result;
use std::collections::HashMap;
use std::time::Duration;

pub async fn tick(app: &App, now: i64) -> Result<()> {
    let _lock = updater::lock(&app.config.data_dir).await?;
    let interrupted = !app.store.applying()?.is_empty();
    let mut containers = docker::containers(&app.config.stacks_dir).await?;
    containers.retain(|c| !app.config.services.get(&c.key()).is_some_and(|s| s.ignore));
    containers.sort_by(|a, b| a.name.cmp(&b.name));
    // A scaled service has several containers; the first one stands for it.
    let mut current: HashMap<String, Container> = HashMap::new();
    for c in containers {
        current.entry(c.key()).or_insert(c);
    }

    let since = app.store.meta("last_event_at")?.and_then(|v| v.parse().ok()).unwrap_or(now - 60);
    let events = docker::events(since, now).await?;

    // We hold the lock, so nothing is applying right now: these were interrupted. This comes
    // before change detection so that a repaired service is not recorded as a new update.
    for u in app.store.applying()? {
        updater::recover(app, &u, current.get(&u.key)).await?;
    }
    if interrupted {
        return Ok(()); // the next cycle starts from what runs now
    }

    let known: HashMap<String, _> = app.store.known()?.into_iter().map(|k| (k.key.clone(), k)).collect();
    for (key, c) in &current {
        if let Some(old) = known.get(key).filter(|old| old.image_id != c.image_id) {
            let applied_at = if c.created_at > 0 && c.created_at <= now { c.created_at } else { now };
            app.store.add_update(old, c, applied_at, now)?;
            eprintln!("update seen: {key}");
        }
        app.store.save_service(c, now)?;
    }

    for update in app.store.watching()? {
        let container = current.get(&update.key);
        watch(app, update, container, &events, now).await?;
    }

    sample(app, &current, now).await?;
    app.store.set_meta("last_event_at", &now.to_string())?;
    Ok(())
}

fn stop_requested(previous: bool, events: &[Event], container_id: &str) -> bool {
    events.iter().filter(|e| e.container_id == container_id).fold(previous, |_, e| e.action != "start")
}

async fn watch(app: &App, mut u: Update, c: Option<&Container>, events: &[Event], now: i64) -> Result<()> {
    let checkpoints = app.config.checkpoint_seconds()?;
    let grace = crate::config::duration(&app.config.interval)?.as_secs() as i64 * 2 + 60;

    if let Some(c) = c {
        u.stop_requested = stop_requested(u.stop_requested, events, &c.id);
    }

    if let (Some(c), Some(url)) = (c, app.config.services.get(&u.key).and_then(|s| s.probe.as_ref()))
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
        } else if now - u.applied_at >= checkpoints[0] {
            // Failures before the first checkpoint are startup time.
            u.probe_failures += 1;
        }
    }

    let observation = match c {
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
    };

    // A one-shot job (a migration) that ended well has nothing left to be watched.
    if observation.one_shot && observation.state == "exited" && observation.exit_code == 0 && !u.stop_requested {
        u.status = "done".into();
        u.decided_at = Some(now);
        if u.origin == "dozy" {
            updater::release_hold(&u.key).await;
        }
        return app.store.save_watch(&u);
    }

    if let Some(reason) = policy::failure(&observation) {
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
                app.config.auto_rollback,
                updater::stateful(app, &u.key),
                now - u.applied_at,
                checkpoints[0],
            )
        {
            match updater::rollback_locked(app, u.id, reason).await {
                Ok(()) => u.status = "rolled_back".into(),
                Err(e) => eprintln!("rollback of {}: {e:#}", u.key),
            }
        }
        if let Err(e) = notify::failure(app, &u).await {
            eprintln!("notification failed: {e:#}");
        }
        return Ok(());
    }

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

    if u.next_checkpoint as usize == checkpoints.len() {
        let evidence = Evidence {
            watched_whole_window: u.detected_at - u.applied_at <= checkpoints[0],
            probe_successes: u.probe_successes,
        };
        u.status = match policy::final_verdict(&observation, &evidence) {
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
            updater::release_hold(&u.key).await;
        }
    }
    app.store.save_watch(&u)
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

async fn sample(app: &App, current: &HashMap<String, Container>, now: i64) -> Result<()> {
    let last: i64 = app.store.meta("last_sample_at")?.and_then(|v| v.parse().ok()).unwrap_or(0);
    if now - last < 300 {
        return Ok(());
    }
    let by_name: HashMap<&str, &str> = current.iter().map(|(key, c)| (c.name.as_str(), key.as_str())).collect();
    match docker::stats().await {
        Ok(stats) => {
            let samples: Vec<_> = stats
                .into_iter()
                .filter_map(|(name, memory, cpu)| Some((by_name.get(name.as_str())?.to_string(), memory, cpu)))
                .collect();
            app.store.add_samples(&samples, now)?;
            app.store.set_meta("last_sample_at", &now.to_string())?;
        }
        // Samples only calibrate future thresholds: losing some never blocks a verdict.
        Err(e) => eprintln!("stats: {e:#}"),
    }
    Ok(())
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
