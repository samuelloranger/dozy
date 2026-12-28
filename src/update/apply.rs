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
pub(super) async fn waiting(app: &App, id: i64) -> Result<(Update, BTreeMap<String, Container>)> {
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
    if lane(app, c) == Lane::Never {
        bail!("excluded");
    }
    Ok((u, containers))
}

/// Applies an update that is waiting, then puts it under watch. A refusal is kept on the update.
/// The actor is journaled with the guards a human overrode; the auto lane
/// passes every guard by construction, so its entries override none.
pub async fn apply(app: &App, id: i64, actor: Actor) -> Result<()> {
    let result = apply_inner(app, id, &actor).await;
    if let Err(e) = &result {
        app.store.set_error(id, &format!("{e:#}"))?;
        if let Ok(Some(u)) = app.store.update(id) {
            journal(app, NewDecision::new(action::APPLY_FAILED, actor).update(id, &u.key).reason(format!("{e:#}")));
        }
    }
    result
}

async fn apply_inner(app: &App, id: i64, actor: &Actor) -> Result<()> {
    let _lock = lock(&app.config.data_dir).await?;
    let (u, containers) = preflight(app, id).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("changed since"))?;
    if docker::image(&u.to_image).await.is_err() {
        docker::pull(u.target_digest.as_deref().context("the image is gone and its digest unknown")?).await?;
    }
    docker::hold(&hold_name(&u.key), &u.from_image).await.context("keeping the previous image")?;

    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    let change = Change { project: project.clone(), services: services.iter().map(|s| s.to_string()).collect() };
    app.store.start_applying(id, &serde_json::to_string(&change)?, now())?;
    let switched = switch_update(&project, &u, true, &services).await;
    let after = remember(app, &project.name, &services).await;
    if !landed(after.as_ref().ok().and_then(|a| a.get(&u.key)), &u.to_image, switched.is_ok()) {
        let cause = switched.err().map_or("the service did not come up with the new image".to_string(), |e| format!("{e:#}"));
        if let Err(back) = switch_update(&project, &u, false, &services).await {
            eprintln!("restoring {}: {back:#}", u.key);
        }
        remember(app, &project.name, &services).await?;
        app.store.set_status(id, "failed", Some("apply failed"), now())?;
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
    // Guards a human may override; backup freshness and the never lane are
    // hard stops in preflight/waiting and can never appear here.
    let guards = match crate::policy::may_apply(&super::rules::candidate(app, c, &u)) {
        Ok(()) => Vec::new(),
        Err(reason) => vec![reason.to_string()],
    };
    let reason = if actor.kind == "auto" {
        "auto lane"
    } else if u.status == "held" {
        // Applying clears the hold; the journal says so instead of a release round-trip.
        "applied from hold"
    } else {
        "asked by the owner"
    };
    journal(app, NewDecision::new(action::APPLY, actor.clone()).update(id, &u.key).reason(reason).guards(guards));
    Ok(())
}
