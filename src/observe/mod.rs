//! One cycle: see what changed, watch what is under watch, decide. Docker is only read.

mod watch;

use crate::docker::{self, Container};
use crate::{App, update};
use anyhow::Result;
use std::collections::HashMap;
use watch::watch;

const FORGET_AFTER: i64 = 3600;

pub async fn tick(app: &App, now: i64) -> Result<()> {
    let _lock = update::lock(&app.config().data_dir).await?;
    // Snoozes reappear and pins lapse on their own, journaled as Dozy's decision.
    update::expire_deferrals(app)?;
    let interrupted = !app.store.applying()?.is_empty();
    let mut containers = docker::containers(&app.config().stacks_dir).await?;
    containers.retain(|c| !app.config().services.get(&c.key()).is_some_and(|s| s.ignore));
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
        update::recover(app, &u, current.get(&u.key)).await?;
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

    // Long enough for a recreation or a `down` and `up`; an empty listing proves nothing.
    if !current.is_empty() {
        for key in app.store.forget_unseen(now - FORGET_AFTER)? {
            for mut u in app.store.watching()?.into_iter().filter(|u| u.key == key) {
                app.store.set_status(u.id, "stopped", Some("removed"), now)?;
                u.verify_verdict = Some("degraded".into());
                u.verify_reason = Some("stopped".into());
                u.verify_evidence = vec!["state:gone".into()];
                u.verify_at = Some(now);
                u.verify_window_seconds = Some(app.config().verification_window_seconds());
                u.verify_recommend_rollback = false;
                if let Err(e) = app.store.save_verification(&u) {
                    eprintln!("verification verdict of {}: {e:#}", u.key);
                }
            }
            update::release_hold(&key).await;
        }
    }

    for update in app.store.watching()? {
        let container = current.get(&update.key);
        watch(app, update, container, &events, now).await?;
    }

    sample(app, &current, now).await?;
    app.store.set_meta("last_event_at", &now.to_string())?;
    Ok(())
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
