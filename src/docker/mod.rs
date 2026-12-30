//! Docker through its CLI. Here and in `journal` it is only read; `change` is what modifies it.

mod change;
mod journal;

pub use change::{Project, hold, pull, release, rename, tag};
pub use journal::{Event, events, log_since, log_tail, logs, stats};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Default)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub project: String,
    pub service: String,
    pub image_id: String,
    pub image_ref: String,
    pub version: Option<String>,
    pub revision: Option<String>,
    pub source: Option<String>,
    pub created_at: i64,
    pub state: String,
    pub exit_code: i64,
    pub health: String,
    pub restarts: i64,
    pub oom: bool,
    pub one_shot: bool,
    pub working_dir: String,
    pub config_files: Vec<String>,
    /// `container:<id>` when it shares another container's network.
    pub network_mode: String,
    /// The image asks not to be updated (Dozy's label, or Arcane's).
    pub opted_out: bool,
}

impl Container {
    pub fn key(&self) -> String {
        format!("{}/{}", self.project, self.service)
    }
}

async fn run(args: &[&str]) -> Result<std::process::Output> {
    let child = Command::new("docker").args(args).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(60), child)
        .await
        .with_context(|| format!("docker {} timed out", args[0]))??;
    if !out.status.success() {
        bail!("docker {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out)
}

async fn stdout(args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&run(args).await?.stdout).into_owned())
}

/// Every compose container whose project lives under `stacks_dir`.
pub async fn containers(stacks_dir: &Path) -> Result<Vec<Container>> {
    // Not set yet: every path "starts with" the empty one, so ask for nothing.
    if stacks_dir.as_os_str().is_empty() {
        return Ok(Vec::new());
    }
    // A container can be removed between the listing and the inspection: list again.
    let mut attempt = 0;
    loop {
        match list(stacks_dir).await {
            Err(e) if attempt < 3 && e.to_string().contains("no such object") => attempt += 1,
            result => return result,
        }
    }
}

/// What runs of one project, wherever it lives: a change in progress must not turn blind
/// because the stacks directory was edited meanwhile.
pub async fn project_containers(project: &str) -> Result<Vec<Container>> {
    let mut all = containers(Path::new("/")).await?;
    all.retain(|c| c.project == project);
    Ok(all)
}

async fn list(stacks_dir: &Path) -> Result<Vec<Container>> {
    // One-off jobs without a compose label come and go all the time: do not even ask about them.
    let ids = stdout(&["ps", "-aq", "--no-trunc", "--filter", "label=com.docker.compose.project"]).await?;
    let ids: Vec<&str> = ids.split_whitespace().collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["inspect"];
    args.extend(&ids);
    let all: Vec<Value> = serde_json::from_str(&stdout(&args).await?).context("docker inspect")?;
    Ok(all.iter().filter_map(|c| parse(c, stacks_dir)).collect())
}

fn parse(c: &Value, stacks_dir: &Path) -> Option<Container> {
    let labels = &c["Config"]["Labels"];
    let label = |name: &str| labels[name].as_str().filter(|s| !s.is_empty()).map(String::from);
    let working_dir = label("com.docker.compose.project.working_dir")?;
    if !Path::new(&working_dir).starts_with(stacks_dir) || label("com.docker.compose.oneoff").as_deref() == Some("True") {
        return None;
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let config_files = label("com.docker.compose.project.config_files")
        .map(|files| files.split(',').map(String::from).collect())
        .unwrap_or_default();
    let opted_out = ["dozy.update", "com.getarcaneapp.arcane.updater"]
        .iter()
        .any(|name| label(name).as_deref() == Some("false"));
    let state = &c["State"];
    let policy = c["HostConfig"]["RestartPolicy"]["Name"].as_str().unwrap_or("no");
    Some(Container {
        id: text(&c["Id"]),
        name: text(&c["Name"]).trim_start_matches('/').to_string(),
        project: label("com.docker.compose.project")?,
        service: label("com.docker.compose.service")?,
        image_id: text(&c["Image"]),
        image_ref: text(&c["Config"]["Image"]),
        version: label("org.opencontainers.image.version"),
        revision: label("org.opencontainers.image.revision"),
        source: label("org.opencontainers.image.source"),
        created_at: chrono::DateTime::parse_from_rfc3339(&text(&c["Created"])).map(|d| d.timestamp()).unwrap_or(0),
        state: text(&state["Status"]),
        exit_code: state["ExitCode"].as_i64().unwrap_or(0),
        health: text(&state["Health"]["Status"]),
        restarts: c["RestartCount"].as_i64().unwrap_or(0),
        oom: state["OOMKilled"].as_bool().unwrap_or(false),
        one_shot: matches!(policy, "no" | "" | "on-failure"),
        working_dir,
        config_files,
        network_mode: text(&c["HostConfig"]["NetworkMode"]),
        opted_out,
    })
}

#[derive(Debug, Clone, Default)]
pub struct Image {
    pub id: String,
    /// `repository@sha256:…`, empty for an image built on this machine.
    pub digests: Vec<String>,
    pub version: Option<String>,
    pub revision: Option<String>,
    pub source: Option<String>,
}

pub async fn image(reference: &str) -> Result<Image> {
    let all: Value = serde_json::from_str(&stdout(&["image", "inspect", reference]).await?)?;
    let i = &all[0];
    let label = |name: &str| i["Config"]["Labels"][name].as_str().filter(|s| !s.is_empty()).map(String::from);
    Ok(Image {
        id: i["Id"].as_str().context("image without id")?.into(),
        digests: i["RepoDigests"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(String::from)).collect(),
        version: label("org.opencontainers.image.version"),
        revision: label("org.opencontainers.image.revision"),
        source: label("org.opencontainers.image.source"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inspect(working_dir: &str) -> Value {
        json!({
            "Id": "abc", "Name": "/web", "Image": "sha256:1", "Created": "2026-01-01T00:00:00Z", "RestartCount": 2,
            "Config": {"Image": "nginx:latest", "Labels": {
                "com.docker.compose.project": "site", "com.docker.compose.service": "web",
                "com.docker.compose.project.working_dir": working_dir,
                "org.opencontainers.image.version": "1.2.3"}},
            "State": {"Status": "running", "ExitCode": 0, "OOMKilled": false, "Health": {"Status": "healthy"}},
            "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}}
        })
    }

    #[test]
    fn only_stacks_under_the_watched_directory_are_read() {
        let found = parse(&inspect("/srv/stacks/site"), Path::new("/srv/stacks")).unwrap();
        assert_eq!((found.key().as_str(), found.restarts, found.one_shot), ("site/web", 2, false));
        assert_eq!(found.version.as_deref(), Some("1.2.3"));
        assert!(parse(&inspect("/tmp/qa"), Path::new("/srv/stacks")).is_none());
        assert!(parse(&inspect("/srv/stacks-old/site"), Path::new("/srv/stacks")).is_none());
    }
}

#[cfg(test)]
mod stacks_tests {
    #[tokio::test]
    async fn an_unset_stacks_dir_watches_nothing() {
        assert!(super::containers(std::path::Path::new("")).await.unwrap().is_empty());
    }
}
