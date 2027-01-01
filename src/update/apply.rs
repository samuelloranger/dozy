//! Applying a waiting update: everything is checked first, and undone if it does not take.

use super::compose::{hold_name, landed, remember, switch_update, with_dependents};
use super::rules::{backup_fresh, lane, stateful};
use super::{containers, journal, lock, stopping};
use crate::docker::{self, Container, Project};
use crate::policy::Lane;
use crate::store::{Actor, NewDecision, Update, action};
use crate::{App, notify, now};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a change is about to touch, written down before touching it.
#[derive(Serialize, Deserialize)]
pub(super) struct Change {
    pub(super) project: Project,
    pub(super) services: Vec<String>,
}

/// Everything that must be true to apply, checked without changing anything.
pub async fn preflight(app: &App, id: i64) -> Result<(Update, BTreeMap<String, Container>)> {
    let (u, containers) = waiting(app, id).await?;
    if stateful(app, &u.key) && !backup_fresh(app, &u.key) {
        bail!("no fresh backup");
    }
    Ok((u, containers))
}

/// The same, the age of the backup left aside.
pub async fn waiting(app: &App, id: i64) -> Result<(Update, BTreeMap<String, Container>)> {
    if stopping(app) {
        bail!("shutting down");
    }
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("not waiting"))?;
    if !matches!(u.status.as_str(), "pending" | "held") {
        bail!("not waiting");
    }
    let containers = containers(app).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("changed since"))?;
    if c.image_id != u.from_image || c.image_ref != u.image_ref {
        bail!("changed since");
    }
    if lane(app, c) == Lane::Never || app.config().services.get(&u.key).is_some_and(|s| s.ignore) {
        bail!("excluded");
    }
    if super::pinned(app, &u.key)?.is_some() {
        bail!("pinned");
    }
    Ok((u, containers))
}

/// Applies an update that is waiting, then puts it under watch. A refusal is kept on the update.
/// The actor is journaled with the guards a human overrode; the auto lane
/// passes every guard by construction, so its entries override none.
pub async fn apply(app: &App, id: i64, actor: Actor) -> Result<()> {
    apply_with(app, id, actor, false, None).await
}

/// Applies one step of an approved planner batch (#18): same path, same
/// hard stops, the journal says the batch was approved.
pub async fn apply_in_batch(app: &App, id: i64, actor: Actor) -> Result<()> {
    apply_with(app, id, actor, false, Some("approved batch")).await
}

/// Applies a force-apply. The signed decision is already on the record, written when it was
/// taken, so that no failure on the way can lose it: success adds nothing to it.
pub async fn force(app: &App, id: i64, actor: Actor) -> Result<()> {
    apply_with(app, id, actor, true, None).await
}

async fn apply_with(app: &App, id: i64, actor: Actor, signed: bool, batch_reason: Option<&str>) -> Result<()> {
    let result = apply_inner(app, id, &actor, signed, batch_reason).await;
    if let Err(e) = &result {
        not_applied(app, id, actor, e)?;
    }
    result
}

/// An apply that did not happen: kept on the update and written to the trail.
pub fn not_applied(app: &App, id: i64, actor: Actor, cause: &anyhow::Error) -> Result<()> {
    // A second click or a stale page: nothing failed, and the update must not say so.
    if cause.to_string() == "not waiting" {
        return Ok(());
    }
    app.store.set_error(id, &format!("{cause:#}"))?;
    if let Some(u) = app.store.update(id)? {
        journal(app, NewDecision::new(action::APPLY_FAILED, actor).update(id, &u.key).reason(format!("{cause:#}")));
    }
    Ok(())
}

async fn apply_inner(app: &App, id: i64, actor: &Actor, signed: bool, batch_reason: Option<&str>) -> Result<()> {
    let _lock = lock(&app.config().data_dir).await?;
    let (u, containers) = preflight(app, id).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("changed since"))?;
    // Guards a human may override, read now: a pull and a recreation take long enough for
    // an image to mature meanwhile. The backup and the never lane are hard stops above.
    let mut guards: Vec<String> = crate::policy::overridden_guards(&super::rules::candidate(app, c, &u))
        .iter().map(|g| g.to_string()).collect();
    // A tag bump is applied before its notes are read: nothing was unknown to anyone then.
    if u.risk_level.is_none() {
        guards.retain(|g| g != "unknown risk");
    }
    if docker::image(&u.to_image).await.is_err() {
        docker::pull(u.target_digest.as_deref().context("the image is gone and its digest unknown")?).await?;
    }
    docker::hold(&hold_name(&u.key), &u.from_image).await.context("keeping the previous image")?;

    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    let change = Change { project: project.clone(), services: services.iter().map(|s| s.to_string()).collect() };
    // The hard stops are re-read after the fetch, not only before it: a
    // pin, a lane moved to `never`, an ignore, or a backup that went stale
    // while the image was pulled must still stop the apply. A skip or a
    // snooze is caught by the guarded claim below.
    if super::pinned(app, &u.key)?.is_some() {
        bail!("pinned");
    }
    let config = app.config();
    let service = config.services.get(&u.key);
    if c.opted_out
        || service.is_some_and(|s| s.ignore)
        || service.and_then(|s| s.lane).unwrap_or(config.default_lane) == Lane::Never
    {
        bail!("excluded");
    }
    if stateful(app, &u.key) && !backup_fresh(app, &u.key) {
        bail!("no fresh backup");
    }
    if !app.store.start_applying(id, &serde_json::to_string(&change)?, now())? {
        bail!("not waiting");
    }
    let switched = switch_update(&project, &u, true, &services).await;
    let after = remember(app, &project.name, &services).await;
    if !landed(after.as_ref().ok().and_then(|a| a.get(&u.key)), &u.to_image, switched.is_ok()) {
        let cause = switched.err().map_or("the service did not come up with the new image".to_string(), |e| format!("{e:#}"));
        if let Err(back) = switch_update(&project, &u, false, &services).await {
            eprintln!("restoring {}: {back:#}", u.key);
        }
        remember(app, &project.name, &services).await?;
        app.store.set_status(id, "failed", Some("apply failed"), now())?;
        // The new image never took: verification failed, previous image
        // already restored above, so no rollback is recommended.
        if let Some(mut failed) = app.store.update(id)? {
            failed.verify_verdict = Some("failed".into());
            failed.verify_reason = Some("apply failed".into());
            failed.verify_evidence = vec!["state:apply-failed".into()];
            failed.verify_at = Some(now());
            failed.verify_window_seconds = Some(app.config().verification_window_seconds());
            failed.verify_recommend_rollback = false;
            let _ = app.store.save_verification(&failed);
        }
        if let Some(u) = app.store.update(id)?
            && let Err(e) = notify::failure(app, &u).await
        {
            eprintln!("notification failed: {e:#}");
        }
        bail!(cause);
    }
    if let Err(e) = switched {
        eprintln!("{}: compose reported an error but the new image runs: {e:#}", u.key);
    }
    if u.to_ref.is_some() {
        app.store.clear_new_tag(&u.key)?;
    }
    app.store.start_watch(id, now())?;
    if !signed {
        let reason = if let Some(reason) = batch_reason {
            reason
        } else if actor.kind == "auto" {
            "auto lane"
        } else if u.status == "held" {
            // Applying clears the hold; the journal says so instead of a release round-trip.
            "applied from hold"
        } else {
            "asked by the owner"
        };
        journal(app, NewDecision::new(action::APPLY, actor.clone()).update(id, &u.key).reason(reason).guards(guards));
    }
    Ok(())
}
