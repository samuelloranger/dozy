//! What the owner asks for: roll back, restart, keep aside.

use super::compose::{release_hold, remember, switch, with_dependents};
use super::{containers, lock, stopping};
use crate::docker::{self, Project};
use crate::{App, now};
use anyhow::{Context, Result, anyhow, bail};

/// Puts the previous image back and never proposes the faulty one again.
pub async fn rollback(app: &App, id: i64, reason: &str) -> Result<()> {
    let _lock = lock(&app.config.data_dir).await?;
    let result = rollback_locked(app, id, reason).await;
    if let Err(e) = &result {
        app.store.set_error(id, &format!("{e:#}"))?;
    }
    result
}

/// For the observer, which already holds the lock.
pub async fn rollback_locked(app: &App, id: i64, reason: &str) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("no update {id}"))?;
    if !matches!(u.status.as_str(), "watching" | "failed" | "ok" | "untested" | "stopped") {
        bail!("update {id} cannot be rolled back (it is {})", u.status);
    }
    let containers = containers(app).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("{} has no container", u.key))?;
    if c.image_id != u.to_image {
        bail!("{} no longer runs that image", u.key);
    }
    docker::image(&u.from_image).await.context("the previous image is gone")?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    switch(&project, &u.from_image, &u.image_ref, &services).await?;
    remember(app, &project.name, &services).await?;
    app.store.set_status(id, "rolled_back", Some(reason), now())?;
    release_hold(&u.key).await;
    Ok(())
}

/// `docker compose restart`, then whatever lives in that container's network.
pub async fn restart(app: &App, key: &str) -> Result<()> {
    if stopping(app) {
        bail!("shutting down");
    }
    let _lock = lock(&app.config.data_dir).await?;
    let containers = containers(app).await?;
    let c = containers.get(key).ok_or_else(|| anyhow!("no service {key}"))?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    project.compose(&["restart", services[0]]).await?;
    if services.len() > 1 {
        let mut args = vec!["restart"];
        args.extend(&services[1..]);
        project.compose(&args).await?;
    }
    remember(app, &project.name, &services).await.map(drop)
}

pub fn set_held(app: &App, id: i64, held: bool) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("no update {id}"))?;
    let (from, to) = if held { ("pending", "held") } else { ("held", "pending") };
    if u.status != from {
        bail!("update {id} is {}", u.status);
    }
    app.store.set_status(id, to, u.reason.as_deref(), now())
}
