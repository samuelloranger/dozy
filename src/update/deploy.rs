//! Deploy webhooks: pull the declared services, start them, keep the outcome.

use super::{containers, lock, stopping};
use crate::docker::{Container, Project};
use crate::{App, now};
use anyhow::{Result, anyhow, bail};
use std::collections::BTreeMap;
use std::time::Duration;

/// Up and healthy, or a one-shot job that ended well (whatever its healthcheck label says since).
fn settled(c: &Container) -> bool {
    if c.one_shot && c.state == "exited" {
        return c.exit_code == 0;
    }
    c.state == "running" && matches!(c.health.as_str(), "healthy" | "")
}

/// A webhook: pull the declared services of one project, start them, and keep the outcome.
pub async fn deploy(app: &App, name: &str) -> Result<String> {
    let row = app.store.deploy_started(name, now())?;
    let outcome = deploy_inner(app, name).await;
    match &outcome {
        Ok(state) if state == "no change" => app.store.deploy_finished(row, "unchanged", "", now())?,
        Ok(_) => app.store.deploy_finished(row, "ok", "", now())?,
        Err(e) => app.store.deploy_finished(row, "failed", &format!("{e:#}"), now())?,
    }
    outcome
}

async fn deploy_inner(app: &App, name: &str) -> Result<String> {
    let hook = app.config.webhooks.iter().find(|w| w.name == name).ok_or_else(|| anyhow!("unknown webhook"))?;
    let held = lock(&app.config.data_dir).await?;
    if stopping(app) {
        bail!("shutting down");
    }
    let before = containers(app).await?;
    let project = before
        .values()
        .find(|c| c.project == hook.project)
        .map(Project::from)
        .unwrap_or_else(|| Project {
            name: hook.project.clone(),
            working_dir: app.config.stacks_dir.join(&hook.project).display().to_string(),
            config_files: Vec::new(),
        });
    let services: Vec<&str> = hook.services.iter().map(String::as_str).collect();
    let mut pull = vec!["pull", "-q"];
    pull.extend(&services);
    project.compose(&pull).await?;
    // With dependencies, so that one-shot migrations run first.
    let mut up = vec!["up", "-d"];
    up.extend(&services);
    project.compose(&up).await?;
    drop(held); // the observer records what changed while we wait for health

    let keys: Vec<String> = services.iter().map(|s| format!("{}/{s}", hook.project)).collect();
    let mut after = BTreeMap::new();
    for _ in 0..60 {
        after = containers(app).await?;
        if keys.iter().all(|k| after.get(k).is_some_and(settled)) {
            let changed = keys.iter().any(|k| before.get(k).map(|c| &c.image_id) != after.get(k).map(|c| &c.image_id));
            return Ok(if changed { "deployed".into() } else { "no change".into() });
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let sick: Vec<&str> = keys
        .iter()
        .filter(|k| !after.get(*k).is_some_and(settled))
        .map(String::as_str)
        .collect();
    bail!("not healthy after 3 minutes: {}", if sick.is_empty() { keys.join(", ") } else { sick.join(", ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_job_counts_as_deployed() {
        let c = |state: &str, health: &str, exit: i64, one_shot: bool| Container {
            state: state.into(), health: health.into(), exit_code: exit, one_shot, ..Default::default()
        };
        assert!(settled(&c("exited", "unhealthy", 0, true)));
        assert!(!settled(&c("exited", "unhealthy", 1, true)));
        assert!(!settled(&c("running", "starting", 0, false)));
        assert!(settled(&c("running", "healthy", 0, false)));
        assert!(!settled(&c("exited", "", 0, false)));
    }
}
