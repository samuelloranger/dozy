//! What happened and what is being used: events, logs, memory and CPU.

use super::{run, stdout};
use anyhow::Result;
use serde_json::Value;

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

/// Recent log lines since a moment, for counting error lines during
/// post-update verification. Bounded: the tail is a sample, and the
/// evidence says so by counting only what was read.
pub async fn log_since(container_id: &str, since: i64, tail: u32) -> Result<String> {
    let (since, tail) = (since.to_string(), tail.to_string());
    let out = run(&["logs", "--since", &since, "--tail", &tail, container_id]).await?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text.lines().map(|l| l.chars().take(500).collect::<String>()).collect::<Vec<_>>().join("\n"))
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

    #[test]
    fn memory_units() {
        assert_eq!(bytes(" 1.5MiB "), Some(1_572_864));
        assert_eq!(bytes("2GiB"), Some(2_147_483_648));
        assert_eq!(bytes("x"), None);
    }
}
