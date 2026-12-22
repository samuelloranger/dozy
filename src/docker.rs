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
    let ids = stdout(&["ps", "-aq", "--no-trunc"]).await?;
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
    })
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
