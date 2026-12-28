//! `dozy.toml` (what to watch, where to notify) and `brain.toml` (who summarizes).

mod sections;
mod summarizer;

pub use sections::{Github, Ntfy, Secret, Service, Webhook};
pub use summarizer::{Backend, Brain};

use crate::i18n::{fill, s};
use crate::policy::Lane;
use anyhow::{Context, Result, bail};
use axum::http::HeaderName;
use serde::Deserialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Only compose projects whose working directory is under this path are watched.
    pub stacks_dir: PathBuf,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Link put in notifications.
    pub public_url: Option<String>,
    /// Header set by the reverse proxy after login. Requests without it are refused.
    pub auth_header: Option<String>,
    /// A secret the reverse proxy adds as `X-Dozy-Proxy`. Without it anything that reaches the
    /// listen address, containers included, can forge the login header.
    pub proxy_secret: Option<Secret>,
    #[serde(default = "default_interval")]
    pub interval: String,
    #[serde(default = "default_checkpoints")]
    pub checkpoints: Vec<String>,
    #[serde(default = "default_digest_at")]
    pub digest_at: String,
    /// UI and summarizer language: "en" (default) or "fr".
    #[serde(default = "default_language")]
    pub language: String,
    /// Daily check for a newer Dozy release: notifies only, applying waits for approval.
    #[serde(default)]
    pub self_update_check: bool,
    /// Pinged after each successful cycle (an external monitor alerts when it stops).
    pub heartbeat_url: Option<String>,
    pub ntfy: Option<Ntfy>,
    #[serde(default)]
    pub github: Github,
    /// Daily time at which new images are fetched and applied. Absent: Dozy only observes.
    pub update_at: Option<String>,
    /// Lane of services without their own setting.
    #[serde(default)]
    pub default_lane: Lane,
    #[serde(default = "default_true")]
    pub auto_rollback: bool,
    /// How long a new image must have been seen before Dozy applies it by itself.
    #[serde(default = "default_min_age")]
    pub min_age: String,
    /// Where database dumps are written by your backup job.
    pub backup_dir: Option<PathBuf>,
    #[serde(default = "default_backup_age")]
    pub backup_max_age: String,
    /// Makes those dumps on request. With it, the page offers "back up, then apply".
    /// Read from dozy.toml only: the settings page cannot set a command.
    pub backup_command: Option<Vec<String>>,
    #[serde(default)]
    pub webhooks: Vec<Webhook>,
    #[serde(default)]
    pub services: HashMap<String, Service>,
}

fn default_true() -> bool { true }
fn default_min_age() -> String { "0s".into() }
fn default_backup_age() -> String { "24h".into() }
fn default_data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".local/share/dozy")
}
fn default_listen() -> String { "127.0.0.1:7430".into() }
fn default_interval() -> String { "30s".into() }
// Under 24 h: a service still under watch is skipped by the daily run.
fn default_checkpoints() -> Vec<String> { ["10m", "1h", "6h", "23h"].map(String::from).to_vec() }
fn default_digest_at() -> String { "07:30".into() }
fn default_language() -> String { "en".into() }

/// Only the languages the UI ships; anything else falls back to English.
pub fn normalize_language(value: &str) -> String {
    match value.trim().to_ascii_lowercase().split(['-', '_']).next() {
        Some("fr") => "fr".into(),
        _ => "en".into(),
    }
}

pub fn duration(text: &str) -> Result<Duration> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.len().saturating_sub(1));
    let n: u64 = number.parse().with_context(|| fill(s().err_bad_duration, &[("text", text.to_string())]))?;
    let seconds = match unit {
        "s" => n,
        "m" => n * 60,
        "h" => n * 3600,
        "d" => n * 86400,
        _ => bail!("{}", fill(s().err_bad_duration_unit, &[("text", text.to_string())])),
    };
    Ok(Duration::from_secs(seconds))
}

impl Config {
    /// `dozy.toml`, with `overrides.toml` from the same directory (written by the settings page) on top.
    pub fn load(path: &Path) -> Result<Self> {
        Self::merged(path, &read_table(&path.with_file_name("overrides.toml"))?)
    }

    fn merged(path: &Path, overrides: &toml::Table) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut table: toml::Table = toml::from_str(&text).context("parsing dozy.toml")?;
        merge(&mut table, overrides);
        let mut config: Config = table.try_into().context("parsing dozy.toml")?;
        if let Some(header) = &config.auth_header {
            HeaderName::from_bytes(header.as_bytes()).context("auth_header must be a valid HTTP header name")?;
        }
        validate_listener_security(&config.listen, config.auth_header.is_some(), config.proxy_secret.is_some())?;
        // An empty value from the settings page means "not set".
        config.update_at = config.update_at.filter(|v| !v.is_empty());
        for service in config.services.values_mut() {
            service.probe = service.probe.take().filter(|v| !v.is_empty());
            service.notes = service.notes.take().filter(|v| !v.is_empty());
        }
        config.language = normalize_language(&config.language);
        duration(&config.min_age)?;
        for service in config.services.values() {
            if let Some(age) = &service.min_age {
                duration(age)?;
            }
            if let Some(probe) = &service.probe
                && !(probe.starts_with("http://") || probe.starts_with("https://"))
            {
                bail!("{}", s().err_probe_http);
            }
        }
        duration(&config.interval)?;
        config.checkpoint_seconds()?;
        duration(&config.backup_max_age)?;
        if config.backup_command.as_ref().is_some_and(|c| c.is_empty()) {
            bail!("{}", s().err_backup_command_empty);
        }
        if let Some(at) = &config.update_at {
            chrono::NaiveTime::parse_from_str(at, "%H:%M").context("update_at must be HH:MM")?;
        }
        if config.services.values().any(|s| s.backup.is_some()) && config.backup_dir.is_none() {
            bail!("{}", s().err_backup_dir_missing);
        }
        chrono::NaiveTime::parse_from_str(&config.digest_at, "%H:%M").context("digest_at must be HH:MM")?;
        Ok(config)
    }

    pub fn checkpoint_seconds(&self) -> Result<Vec<i64>> {
        let mut all = Vec::new();
        for text in &self.checkpoints {
            all.push(duration(text)?.as_secs() as i64);
        }
        if all.is_empty() || !all.windows(2).all(|w| w[0] < w[1]) {
            bail!("{}", s().err_checkpoints);
        }
        Ok(all)
    }
}

/// Without proxy authentication, only literal loopback IP addresses are safe listeners.
fn loopback_listener(listen: &str) -> bool {
    listen.parse::<SocketAddr>().is_ok_and(|address| address.ip().is_loopback())
}

fn validate_listener_security(listen: &str, has_auth_header: bool, has_proxy_secret: bool) -> Result<()> {
    if !loopback_listener(listen) && (!has_auth_header || !has_proxy_secret) {
        bail!("{}", s().err_listen_auth);
    }
    Ok(())
}

fn read_table(path: &Path) -> Result<toml::Table> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(e.into()),
    }
}

/// Tables are merged key by key; anything else is replaced.
fn merge(base: &mut toml::Table, over: &toml::Table) {
    for (key, value) in over {
        match (base.get_mut(key), value) {
            (Some(toml::Value::Table(into)), toml::Value::Table(from)) => merge(into, from),
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Changes settings from the page. Nothing is written unless the result still loads.
pub fn save_overrides(path: &Path, change: toml::Table) -> Result<()> {
    let file = path.with_file_name("overrides.toml");
    let mut overrides = read_table(&file)?;
    merge(&mut overrides, &change);
    Config::merged(path, &overrides)?;
    let text = format!("# Written by Dozy's settings page; it wins over dozy.toml.\n{}", toml::to_string(&overrides)?);
    let temporary = file.with_extension("tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_normalize_to_en_or_fr() {
        assert_eq!(normalize_language("fr"), "fr");
        assert_eq!(normalize_language("fr-CA"), "fr");
        assert_eq!(normalize_language("EN"), "en");
        assert_eq!(normalize_language(""), "en");
        assert_eq!(normalize_language("de"), "en");
    }

    #[test]
    fn durations() {
        assert_eq!(duration("10m").unwrap().as_secs(), 600);
        assert!(duration("10").is_err());
        assert!(duration("").is_err());
    }

    #[test]
    fn non_loopback_listeners_require_both_proxy_auth_settings() {
        assert!(validate_listener_security("127.0.0.1:7430", false, false).is_ok());
        assert!(validate_listener_security("[::1]:7430", false, false).is_ok());
        assert!(validate_listener_security("0.0.0.0:7430", true, false).is_err());
        assert!(validate_listener_security("0.0.0.0:7430", false, true).is_err());
        assert!(validate_listener_security("0.0.0.0:7430", true, true).is_ok());
        assert!(validate_listener_security("localhost:7430", false, false).is_err());
    }

    #[test]
    fn settings_from_the_page_win_and_bad_ones_are_refused() {
        let dir = std::env::temp_dir().join(format!("dozy-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dozy.toml");
        std::fs::write(&path, "stacks_dir = \"/s\"\nupdate_at = \"06:00\"\n[services.\"a/b\"]\nbackup = \"x\"\n").unwrap();
        std::fs::write(&path, "stacks_dir = \"/s\"\nupdate_at = \"06:00\"\n").unwrap();
        let change: toml::Table = toml::from_str("update_at = \"\"\n[services.\"a/b\"]\nlane = \"never\"").unwrap();
        save_overrides(&path, change).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.update_at, None);
        assert_eq!(config.services["a/b"].lane, Some(Lane::Never));
        assert!(save_overrides(&path, toml::from_str("min_age = \"soon\"").unwrap()).is_err());
        assert!(Config::load(&path).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
