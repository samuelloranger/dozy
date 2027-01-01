//! Everything that changes Docker.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::time::Duration;
use super::Container;
use tokio::process::Command;

/// Where compose commands for one project run.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Project {
    pub name: String,
    pub working_dir: String,
    pub config_files: Vec<String>,
}

impl From<&Container> for Project {
    fn from(c: &Container) -> Self {
        Project { name: c.project.clone(), working_dir: c.working_dir.clone(), config_files: c.config_files.clone() }
    }
}

async fn change(args: &[String], seconds: u64) -> Result<String> {
    // Its own process group: stopping Dozy (or Ctrl-C) must not cut a recreation in half.
    let child = Command::new("docker").args(args).process_group(0).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(seconds), child)
        .await
        .with_context(|| format!("docker {} timed out", args.join(" ")))??;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = error.trim().lines().rev().take(3).collect();
        bail!("docker {}: {}", args[0], tail.into_iter().rev().collect::<Vec<_>>().join(" / "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl Project {
    pub async fn compose(&self, args: &[&str]) -> Result<String> {
        let mut all = vec!["compose".to_string(), "-p".into(), self.name.clone()];
        all.extend(["--project-directory".to_string(), self.working_dir.clone()]);
        for file in &self.config_files {
            all.extend(["-f".to_string(), file.clone()]);
        }
        all.extend(args.iter().map(|a| a.to_string()));
        change(&all, 1800).await
    }

    /// The image each service pulls according to the compose files right now.
    /// Services with a `build:` section are left out: their images are made on this machine.
    pub async fn declared_images(&self) -> Result<std::collections::HashMap<String, String>> {
        let config: Value = serde_json::from_str(&self.compose(&["config", "--format", "json"]).await?)?;
        Ok(config["services"]
            .as_object()
            .map(|services| {
                services
                    .iter()
                    .filter(|(_, v)| v["build"].is_null())
                    .filter_map(|(k, v)| Some((k.clone(), v["image"].as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// What each service depends on, from the compose files (`depends_on`,
    /// short or long form), for the planner's ordering (#18).
    pub async fn dependencies(&self) -> Result<std::collections::HashMap<String, Vec<String>>> {
        let config: Value = serde_json::from_str(&self.compose(&["config", "--format", "json"]).await?)?;
        Ok(parse_dependencies(&config))
    }

    /// The services this project builds on this machine.
    pub async fn built_services(&self) -> Result<std::collections::HashSet<String>> {
        let config: Value = serde_json::from_str(&self.compose(&["config", "--format", "json"]).await?)?;
        Ok(config["services"]
            .as_object()
            .map(|services| services.iter().filter(|(_, v)| !v["build"].is_null()).map(|(k, _)| k.clone()).collect())
            .unwrap_or_default())
    }
}

pub async fn pull(reference: &str) -> Result<()> {
    change(&["pull".into(), "-q".into(), reference.into()], 1800).await.map(drop)
}

pub async fn tag(image_id: &str, reference: &str) -> Result<()> {
    change(&["tag".into(), image_id.into(), reference.into()], 60).await.map(drop)
}

/// A stopped container keeps an image safe from `docker image prune -a`; a tag would not.
pub async fn hold(name: &str, image_id: &str) -> Result<()> {
    release(name).await;
    change(&["create".into(), "--name".into(), name.into(), "--label".into(), "dozy.hold=1".into(), image_id.into()], 60)
        .await
        .map(drop)
}

pub async fn rename(from: &str, to: &str) -> Result<()> {
    change(&["rename".into(), from.into(), to.into()], 60).await.map(drop)
}

/// Removes a hold, with the anonymous volumes its image declares. Nothing to remove is fine.
pub async fn release(name: &str) {
    let _ = change(&["rm".into(), "-f".into(), "-v".into(), name.into()], 60).await;
}

/// `depends_on` as compose renders it: a list of names, or a map whose
/// keys are the names (long form carries conditions beside them).
fn parse_dependencies(config: &Value) -> std::collections::HashMap<String, Vec<String>> {
    config["services"]
        .as_object()
        .map(|services| {
            services
                .iter()
                .map(|(name, service)| {
                    let depends = match &service["depends_on"] {
                        Value::Array(items) => {
                            items.iter().filter_map(|item| item.as_str().map(String::from)).collect()
                        }
                        Value::Object(map) => map.keys().cloned().collect(),
                        _ => Vec::new(),
                    };
                    (name.clone(), depends)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dependencies_read_both_compose_forms() {
        let config = json!({"services": {
            "app": {"depends_on": ["db", "cache"]},
            "worker": {"depends_on": {"db": {"condition": "service_healthy"}}},
            "db": {}
        }});
        let deps = parse_dependencies(&config);
        assert_eq!(deps["app"], ["db", "cache"]);
        assert_eq!(deps["worker"], ["db"]);
        assert!(deps["db"].is_empty());
        assert!(parse_dependencies(&json!({})).is_empty());
    }
}
