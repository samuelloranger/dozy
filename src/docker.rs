//! Read-only view of Docker through its CLI. This module never changes anything.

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
    // A container can be removed between the listing and the inspection: list again.
    let mut attempt = 0;
    loop {
        match list(stacks_dir).await {
            Err(e) if attempt < 3 && e.to_string().contains("no such object") => attempt += 1,
            result => return result,
        }
    }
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

// ---- Changes. Everything above only reads. ----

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

/// Removes a hold, with the anonymous volumes its image declares. Nothing to remove is fine.
pub async fn release(name: &str) {
    let _ = change(&["rm".into(), "-f".into(), "-v".into(), name.into()], 60).await;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub container_id: String,
    pub action: String,
}

/// `kill`, `stop` and `start` events, oldest first: they tell a requested stop from a crash.
pub async fn events(since: i64, until: i64) -> Result<Vec<Event>> {
    let (since, until) = (since.to_string(), until.to_string());
    let out = stdout(&[
        "events", "--since", &since, "--until", &until, "--filter", "type=container",
        "--filter", "event=kill", "--filter", "event=stop", "--filter", "event=start",
        "--format", "{{json .}}",
    ])
    .await?;
    Ok(out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|e| {
            Some(Event { container_id: e["Actor"]["ID"].as_str()?.into(), action: e["Action"].as_str()?.into() })
        })
        .collect())
}

/// The end of a container's log, for the service page. Shown, never stored or sent.
pub async fn logs(container_id: &str, lines: u32) -> Result<String> {
    let lines = lines.to_string();
    let out = run(&["logs", "--tail", &lines, "--timestamps", container_id]).await?;
    let mut all: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&out.stderr).lines())
        .map(|l| l.chars().take(500).collect())
        .collect();
    // Both streams start with a timestamp, so sorting puts them back in order.
    all.sort();
    Ok(all.join("\n"))
}

/// Last log lines, kept locally to show around a failure. Never sent anywhere.
pub async fn log_tail(container_id: &str, since: i64) -> Result<String> {
    let since = since.to_string();
    let out = run(&["logs", "--since", &since, "--tail", "30", container_id]).await?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text.lines().map(|l| l.chars().take(300).collect::<String>()).collect::<Vec<_>>().join("\n"))
}

/// (container name, memory in bytes, CPU percent). Collected to calibrate thresholds later.
pub async fn stats() -> Result<Vec<(String, i64, f64)>> {
    let out = stdout(&["stats", "--no-stream", "--format", "{{json .}}"]).await?;
    Ok(out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|s| {
            let memory = bytes(s["MemUsage"].as_str()?.split('/').next()?)?;
            let cpu = s["CPUPerc"].as_str()?.trim_end_matches('%').parse().ok()?;
            Some((s["Name"].as_str()?.into(), memory, cpu))
        })
        .collect())
}

fn bytes(text: &str) -> Option<i64> {
    let text = text.trim();
    let split = text.find(|c: char| c.is_ascii_alphabetic())?;
    let number: f64 = text[..split].parse().ok()?;
    let unit: f64 = match &text[split..] {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => return None,
    };
    Some((number * unit) as i64)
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

    #[test]
    fn memory_units() {
        assert_eq!(bytes(" 1.5MiB "), Some(1_572_864));
        assert_eq!(bytes("2GiB"), Some(2_147_483_648));
        assert_eq!(bytes("x"), None);
    }
}
