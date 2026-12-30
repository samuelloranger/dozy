//! What the owner asks for: roll back, restart, keep aside.

use super::compose::{release_hold, remember, switch_update, with_dependents};
use super::{containers, journal, lock, stopping};
use crate::docker::{self, Container, Project};
use crate::i18n::{fill, s};
use crate::store::{Actor, NewDecision, Update, action};
use crate::{App, now};
use anyhow::{Context, Result, anyhow, bail};
use std::collections::BTreeMap;

/// The states a rollback starts from.
fn can_leave(status: &str) -> bool {
    matches!(status, "watching" | "failed" | "ok" | "untested" | "stopped")
}

/// Going back means something only while the service runs the image of this
/// update: after a failed apply the previous one is already there.
fn replaces(u: &Update, running_image: Option<&str>) -> bool {
    can_leave(&u.status) && running_image == Some(u.to_image.as_str())
}

/// Whether the pages may offer a rollback: what `roll_back` would accept.
pub async fn can_roll_back(u: &Update, running: &BTreeMap<String, Container>) -> bool {
    replaces(u, running.get(&u.key).map(|c| c.image_id.as_str())) && docker::image(&u.from_image).await.is_ok()
}

/// Puts the previous image back and never proposes the faulty one again.
pub async fn rollback(app: &App, id: i64, reason: &str, actor: Actor) -> Result<()> {
    let _lock = lock(&app.config().data_dir).await?;
    let result = rollback_locked(app, id, reason, actor).await;
    if let Err(e) = &result {
        app.store.set_error(id, &format!("{e:#}"))?;
    }
    result
}

/// For the observer, which already holds the lock.
pub async fn rollback_locked(app: &App, id: i64, reason: &str, actor: Actor) -> Result<()> {
    let result = roll_back(app, id, reason, actor.clone()).await;
    if let Err(e) = &result
        && let Some(u) = app.store.update(id)?
    {
        journal(app, NewDecision::new(action::ROLLBACK_FAILED, actor).update(id, &u.key).reason(format!("{e:#}")));
    }
    result
}

async fn roll_back(app: &App, id: i64, reason: &str, actor: Actor) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("{}", fill(s().err_no_update, &[("id", id.to_string())])))?;
    if !can_leave(&u.status) {
        bail!("{}", fill(s().err_cannot_roll_back, &[("id", id.to_string()), ("status", u.status.clone())]));
    }
    let containers = containers(app).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("{}", fill(s().err_no_container, &[("key", u.key.clone())])))?;
    if c.image_id != u.to_image {
        bail!("{}", fill(s().err_no_longer_runs, &[("key", u.key.clone())]));
    }
    docker::image(&u.from_image).await.context(s().err_previous_gone)?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    switch_update(&project, &u, false, &services).await?;
    remember(app, &project.name, &services).await?;
    app.store.set_status(id, "rolled_back", Some(reason), now())?;
    release_hold(&u.key).await;
    // A human rolling back a stateful service overrides the guard that keeps
    // automatic rollback away from data.
    let guards = if actor.kind != "auto" && super::rules::stateful(app, &u.key) {
        vec!["stateful service".to_string()]
    } else {
        Vec::new()
    };
    journal(app, NewDecision::new(action::ROLLBACK, actor).update(id, &u.key).reason(reason).guards(guards));
    Ok(())
}

/// `docker compose restart`, then whatever lives in that container's network.
pub async fn restart(app: &App, key: &str, actor: Actor) -> Result<()> {
    let result = restart_now(app, key, actor.clone()).await;
    if let Err(e) = &result {
        journal(app, NewDecision::new(action::RESTART_FAILED, actor).service(key).reason(format!("{e:#}")));
    }
    result
}

async fn restart_now(app: &App, key: &str, actor: Actor) -> Result<()> {
    if stopping(app) {
        bail!("shutting down");
    }
    let _lock = lock(&app.config().data_dir).await?;
    let containers = containers(app).await?;
    let c = containers.get(key).ok_or_else(|| anyhow!("{}", fill(s().err_no_service, &[("key", key.to_string())])))?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    project.compose(&["restart", services[0]]).await?;
    if services.len() > 1 {
        let mut args = vec!["restart"];
        args.extend(&services[1..]);
        project.compose(&args).await?;
    }
    remember(app, &project.name, &services).await?;
    journal(app, NewDecision::new(action::RESTART, actor).service(key).reason("asked by the owner"));
    Ok(())
}

pub fn set_held(app: &App, id: i64, held: bool, actor: Actor) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("{}", fill(s().err_no_update, &[("id", id.to_string())])))?;
    let (from, to) = if held { ("pending", "held") } else { ("held", "pending") };
    if u.status != from {
        bail!("{}", fill(s().err_update_is, &[("id", id.to_string()), ("status", u.status.clone())]));
    }
    app.store.set_status(id, to, u.reason.as_deref(), now())?;
    let entry = if held { action::HOLD } else { action::RELEASE };
    journal(app, NewDecision::new(entry, actor).update(id, &u.key).reason("asked by the owner"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rollback_needs_the_new_image_to_be_running() {
        let u = Update { status: "failed".into(), from_image: "old".into(), to_image: "new".into(), ..Default::default() };
        assert!(replaces(&u, Some("new")));
        // A failed apply leaves the previous image in place.
        assert!(!replaces(&u, Some("old")));
        assert!(!replaces(&u, None));
        assert!(!replaces(&Update { status: "rolled_back".into(), ..u }, Some("new")));
    }
}
