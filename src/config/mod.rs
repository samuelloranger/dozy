//! `dozy.toml` (what to watch, where to notify) and `brain.toml` (who summarizes).

pub mod secrets;
mod sections;
mod summarizer;

pub use sections::{Github, Ntfy, Secret, Service, Webhook};
pub use summarizer::{Backend, Brain};

use crate::i18n::{fill, s};
use crate::policy::{Lane, UnknownRisk};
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
    /// Empty on a fresh install until it is set in Settings.
    #[serde(default)]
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
    /// Master switch for automatic rollback. On its own it rolls nothing
    /// back: a service must also opt in (`services.<key>.auto_rollback`,
    /// default off), be stateless, and fail verification in its window.
    #[serde(default = "default_true")]
    pub auto_rollback: bool,
    /// Post-update verification window (#19), in Settings, not .env.
    #[serde(default = "default_verification_window")]
    pub verification_window: String,
    /// Error lines in recent logs at or above this count degrade the verdict.
    #[serde(default = "default_verification_log_errors")]
    pub verification_log_errors: i64,
    #[serde(default = "default_true")]
    pub verification_health: bool,
    #[serde(default = "default_true")]
    pub verification_restarts: bool,
    #[serde(default = "default_true")]
    pub verification_probe: bool,
    #[serde(default = "default_true")]
    pub verification_logs: bool,
    /// How long a new image must have been seen before Dozy applies it by itself.
    #[serde(default = "default_min_age")]
    pub min_age: String,
    /// The smart planner (#18) proposes an ordered safe batch on Home.
    /// Settings page only, like the verification settings.
    #[serde(default = "default_true")]
    pub planner_enabled: bool,
    /// Most updates one proposed batch may contain.
    #[serde(default = "default_planner_max_batch")]
    pub planner_max_batch: i64,
    /// Preferred maintenance window (`HH:MM`). Absent: suggested from the
    /// times the owner actually applies and snoozes updates.
    pub planner_window: Option<String>,
    /// Notes risk score (0-100) at or above which an auto update waits (#17).
    #[serde(default = "default_risk_threshold")]
    pub risk_threshold: i64,
    /// What an unknown risk (no notes) does on the auto lane.
    #[serde(default)]
    pub unknown_risk: UnknownRisk,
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
    /// Settings currently overridden by a `DOZY_*` environment variable
    /// (environment > database > file). The page badges and disables them.
    #[serde(skip)]
    pub managed_env: Vec<String>,
}

fn default_true() -> bool { true }
fn default_verification_window() -> String { "10m".into() }
fn default_verification_log_errors() -> i64 { 10 }
fn default_min_age() -> String { "0s".into() }
fn default_risk_threshold() -> i64 { 60 }
fn default_planner_max_batch() -> i64 { 10 }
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
    // Split on the last character, not the last byte: a multibyte unit
    // typed in Settings (`10é`) is a bad duration, not a panic.
    let Some((number, unit)) = text.char_indices().last().map(|(at, _)| text.split_at(at)) else {
        bail!("{}", fill(s().err_bad_duration, &[("text", text.to_string())]));
    };
    let n: u64 = number.parse().with_context(|| fill(s().err_bad_duration, &[("text", text.to_string())]))?;
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => bail!("{}", fill(s().err_bad_duration_unit, &[("text", text.to_string())])),
    };
    let seconds = n
        .checked_mul(factor)
        .with_context(|| fill(s().err_bad_duration, &[("text", text.to_string())]))?;
    // Consumers read the result as i64 seconds; refuse anything that would wrap.
    if seconds > i64::MAX as u64 {
        bail!("{}", fill(s().err_bad_duration, &[("text", text.to_string())]));
    }
    Ok(Duration::from_secs(seconds))
}

impl Config {
    /// The bootstrap keys only, from the file and the environment: what Dozy
    /// needs to open its database. Everything else comes from the database.
    pub fn load(path: &Path) -> Result<Self> {
        let mut table = Self::file_owned(path)?;
        apply_env_overrides(&mut table)?;
        table.retain(|key, _| Self::bootstrap_keys().contains(&key));
        Self::from_table(table, false)
    }

    /// The files as written. A missing file is a fresh install: defaults apply
    /// and everything non-bootstrap is configured from the Settings page.
    pub fn file_table(path: &Path) -> Result<toml::Table> {
        let mut table = read_table(path)?;
        merge(&mut table, &read_table(&path.with_file_name("overrides.toml"))?);
        Ok(table)
    }

    /// Keys that stay in the bootstrap file/environment and can never be set
    /// from the page: where Dozy listens, where its data lives, how the proxy
    /// authenticates, and the backup command it may execute.
    pub fn bootstrap_keys() -> [&'static str; 6] {
        ["data_dir", "listen", "auth_header", "proxy_secret", "backup_command", "opencode_bin"]
    }

    /// First-boot import: every value already in the files that the page owns
    /// becomes the initial database overlay, then editable in Settings.
    pub fn import_overlay(path: &Path) -> Result<toml::Table> {
        let mut overlay = Self::file_table(path)?;
        for key in Self::bootstrap_keys() {
            overlay.remove(key);
        }
        strip_external_sources(&mut overlay);
        if let Some(ntfy) = overlay.get("ntfy").and_then(toml::Value::as_table) {
            let has = |key: &str, env: &str| {
                ntfy.get(key).and_then(toml::Value::as_str).is_some_and(|v| !v.is_empty()) || std::env::var_os(env).is_some()
            };
            if has("url", "DOZY_NTFY_URL") != has("topic", "DOZY_NTFY_TOPIC") {
                bail!("ntfy url and topic must be set together");
            }
        }
        Ok(overlay)
    }

    /// What is still read from the files after the import: the bootstrap keys
    /// and the secret sources (variable, env file, command) declared there.
    fn file_owned(path: &Path) -> Result<toml::Table> {
        let mut table = Self::file_table(path)?;
        // The rest of the file no longer applies, but a typo in it still fails loudly.
        table.clone().try_into::<Config>().context("parsing dozy.toml")?;
        table.retain(|key, value| {
            if Self::bootstrap_keys().contains(&key) {
                return true;
            }
            let Some(section) = value.as_table_mut().filter(|_| SECRET_SECTIONS.contains(&key)) else {
                return false;
            };
            section.retain(|source, _| EXTERNAL_SOURCES.contains(&source));
            !section.is_empty()
        });
        Ok(table)
    }

    /// Whether the ntfy token comes from outside the page, even while ntfy is off.
    pub fn external_ntfy_token(path: &Path) -> Result<bool> {
        Ok(Self::file_owned(path)?.contains_key("ntfy") || std::env::var_os("DOZY_NTFY_TOKEN").is_some())
    }

    /// The files' own keys plus the database overlay. Keys the files own are
    /// dropped from the overlay, never honoured.
    pub fn apply_overlay(path: &Path, overlay: &toml::Table) -> Result<Self> {
        let mut table = Self::file_owned(path)?;
        let external: Vec<&str> = SECRET_SECTIONS.into_iter().filter(|s| table.contains_key(*s)).collect();
        let mut overlay = overlay.clone();
        for key in Self::bootstrap_keys() {
            overlay.remove(key);
        }
        strip_external_sources(&mut overlay);
        merge(&mut table, &overlay);
        for section in external {
            if let Some(toml::Value::Table(section)) = table.get_mut(section) {
                section.remove("token_file");
            }
        }
        Self::from_table(table, true)
    }

    fn from_table(mut table: toml::Table, apply_env: bool) -> Result<Self> {
        let managed_env = if apply_env { apply_env_overrides(&mut table)? } else { Vec::new() };
        let mut config: Config = table.try_into().context("parsing dozy.toml")?;
        config.managed_env = managed_env;
        if let Some(header) = &config.auth_header {
            HeaderName::from_bytes(header.as_bytes()).context("auth_header must be a valid HTTP header name")?;
        }
        validate_listener_security(&config.listen, config.auth_header.is_some(), config.proxy_secret.is_some())?;
        // An empty value from the settings page means "not set".
        config.update_at = config.update_at.filter(|v| !v.is_empty());
        config.public_url = config.public_url.filter(|v| !v.is_empty());
        config.heartbeat_url = config.heartbeat_url.filter(|v| !v.is_empty());
        config.planner_window = config.planner_window.filter(|v| !v.is_empty());
        config.backup_dir = config.backup_dir.filter(|v| !v.as_os_str().is_empty());
        // An empty token_file is the overlay's way of clearing a stored secret.
        for secret in [
            config.ntfy.as_mut().map(|n| &mut n.token),
            Some(&mut config.github.token),
            config.proxy_secret.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            if secret.token_file.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
                secret.token_file = None;
            }
        }
        if config.ntfy.as_ref().is_some_and(|n| n.url.is_empty() && n.topic.is_empty()) {
            config.ntfy = None;
        }
        if let Some(ntfy) = &config.ntfy
            && (ntfy.url.is_empty() || ntfy.topic.is_empty())
        {
            // Refused when saved from the page. Here it can only come from a
            // variable set or removed since, which must not stop Dozy.
            eprintln!("ntfy is off until both its url and its topic are set");
            config.ntfy = None;
        }
        for service in config.services.values_mut() {
            service.probe = service.probe.take().filter(|v| !v.is_empty());
            service.notes = service.notes.take().filter(|v| !v.is_empty());
            service.backup = service.backup.take().filter(|v| !v.is_empty());
            service.min_age = service.min_age.take().filter(|v| !v.is_empty());
        }
        config.language = normalize_language(&config.language);
        if !(1..=50).contains(&config.planner_max_batch) {
            bail!("{}", s().err_planner_max_batch);
        }
        if !(1..=100).contains(&config.risk_threshold) {
            bail!("{}", s().err_risk_threshold);
        }
        let window = duration(&config.verification_window)?.as_secs();
        if !(60..=86400).contains(&window) {
            bail!("{}", s().err_verification_window);
        }
        if !(1..=1000).contains(&config.verification_log_errors) {
            bail!("{}", s().err_verification_log_errors);
        }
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
        // A zero interval would spin the observer against Docker in a
        // busy loop; the cycle period has a floor like every other window.
        if duration(&config.interval)?.as_secs() == 0 {
            bail!("{}", s().err_interval);
        }
        config.checkpoint_seconds()?;
        duration(&config.backup_max_age)?;
        if config.backup_command.as_ref().is_some_and(|c| c.is_empty()) {
            bail!("{}", s().err_backup_command_empty);
        }
        // Times are kept as HH:MM: "6:00" is accepted, but a time field cannot show it.
        let clock = |at: &str| chrono::NaiveTime::parse_from_str(at, "%H:%M").map(|t| t.format("%H:%M").to_string());
        if let Some(at) = &config.update_at {
            config.update_at = Some(clock(at).context("update_at must be HH:MM")?);
        }
        if config.services.values().any(|s| s.backup.is_some()) && config.backup_dir.is_none() {
            bail!("{}", s().err_backup_dir_missing);
        }
        config.digest_at = clock(&config.digest_at).context("digest_at must be HH:MM")?;
        if let Some(at) = &config.planner_window {
            config.planner_window = Some(clock(at).context("planner_window must be HH:MM")?);
        }
        Ok(config)
    }

    /// The verification window in seconds (validated at load).
    pub fn verification_window_seconds(&self) -> i64 {
        duration(&self.verification_window).map_or(600, |d| d.as_secs() as i64)
    }

    pub fn verification_checks(&self) -> crate::verify::Checks {
        crate::verify::Checks {
            health: self.verification_health,
            restarts: self.verification_restarts,
            probe: self.verification_probe,
            logs: self.verification_logs,
        }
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


/// Environment overrides: `DOZY_<SETTING>` beats the database overlay and
/// the file, for every scalar setting. Collections (services, webhooks) and
/// commands (backup_command, opencode paths) deliberately have no env form:
/// they are structured data edited per item in the page, and an opaque JSON
/// blob in the environment would defeat that. Secret values can be supplied
/// directly (`DOZY_NTFY_TOKEN`, `DOZY_GITHUB_TOKEN` or legacy `GITHUB_TOKEN`,
/// `DOZY_PROXY_SECRET`); only the variable name is stored, never the value.
/// Returns the UI field names now managed by the environment.
fn apply_env_overrides(table: &mut toml::Table) -> Result<Vec<String>> {
    let mut managed = Vec::new();
    let mut set = |table: &mut toml::Table, env: &str, field: &str, value: toml::Value| {
        table.insert(field.to_string(), value);
        managed.push(field.to_string());
        let _ = env;
    };
    for (env, field) in [
        ("DOZY_STACKS_DIR", "stacks_dir"),
        ("DOZY_DATA_DIR", "data_dir"),
        ("DOZY_LISTEN", "listen"),
        ("DOZY_PUBLIC_URL", "public_url"),
        ("DOZY_AUTH_HEADER", "auth_header"),
        ("DOZY_INTERVAL", "interval"),
        ("DOZY_DIGEST_AT", "digest_at"),
        ("DOZY_LANGUAGE", "language"),
        ("DOZY_HEARTBEAT_URL", "heartbeat_url"),
        ("DOZY_UPDATE_AT", "update_at"),
        ("DOZY_DEFAULT_LANE", "default_lane"),
        ("DOZY_MIN_AGE", "min_age"),
        ("DOZY_UNKNOWN_RISK", "unknown_risk"),
        ("DOZY_BACKUP_DIR", "backup_dir"),
        ("DOZY_BACKUP_MAX_AGE", "backup_max_age"),
    ] {
        if let Ok(value) = std::env::var(env) {
            set(table, env, field, toml::Value::from(value));
        }
    }
    for (env, field) in [("DOZY_SELF_UPDATE_CHECK", "self_update_check"), ("DOZY_AUTO_ROLLBACK", "auto_rollback")] {
        if let Ok(value) = std::env::var(env) {
            let parsed = match value.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" | "on" => true,
                "false" | "no" | "0" | "off" => false,
                _ => bail!("{env} must be a boolean (true/false)"),
            };
            set(table, env, field, toml::Value::from(parsed));
        }
    }
    if let Ok(value) = std::env::var("DOZY_RISK_THRESHOLD") {
        let parsed: i64 = value.trim().parse().map_err(|_| anyhow::anyhow!("DOZY_RISK_THRESHOLD must be a number from 1 to 100"))?;
        set(table, "DOZY_RISK_THRESHOLD", "risk_threshold", toml::Value::from(parsed));
    }
    if let Ok(value) = std::env::var("DOZY_CHECKPOINTS") {
        let items: Vec<toml::Value> = value.split(',').map(|v| toml::Value::from(v.trim())).filter(|v| !v.as_str().unwrap_or("").is_empty()).collect();
        set(table, "DOZY_CHECKPOINTS", "checkpoints", toml::Value::Array(items));
    }
    // ntfy url/topic/token and the GitHub/proxy secrets.
    let mut ntfy = match table.get("ntfy") {
        Some(toml::Value::Table(existing)) => existing.clone(),
        _ => toml::Table::new(),
    };
    let mut ntfy_touched = false;
    for (env, field, ui) in [("DOZY_NTFY_URL", "url", "ntfy_url"), ("DOZY_NTFY_TOPIC", "topic", "ntfy_topic")] {
        if let Ok(value) = std::env::var(env) {
            ntfy.insert(field.to_string(), toml::Value::from(value));
            managed.push(ui.to_string());
            ntfy_touched = true;
        }
    }
    if std::env::var_os("DOZY_NTFY_TOKEN").is_some() && ntfy.contains_key("url") && ntfy.contains_key("topic") {
        ntfy.insert("token_env".to_string(), toml::Value::from("DOZY_NTFY_TOKEN"));
        ntfy.remove("token_file");
        managed.push("ntfy_token".to_string());
        ntfy_touched = true;
    }
    if ntfy_touched {
        table.insert("ntfy".to_string(), toml::Value::Table(ntfy));
    }
    let github_env = if std::env::var_os("DOZY_GITHUB_TOKEN").is_some() {
        Some("DOZY_GITHUB_TOKEN")
    } else if std::env::var_os("GITHUB_TOKEN").is_some() {
        Some("GITHUB_TOKEN")
    } else {
        None
    };
    if let Some(env) = github_env {
        let mut github = match table.get("github") {
            Some(toml::Value::Table(existing)) => existing.clone(),
            _ => toml::Table::new(),
        };
        github.insert("token_env".to_string(), toml::Value::from(env));
        github.remove("token_file");
        table.insert("github".to_string(), toml::Value::Table(github));
        managed.push("github_token".to_string());
    }
    if std::env::var_os("DOZY_PROXY_SECRET").is_some() {
        let mut proxy = toml::Table::new();
        proxy.insert("token_env".to_string(), toml::Value::from("DOZY_PROXY_SECRET"));
        table.insert("proxy_secret".to_string(), toml::Value::Table(proxy));
        managed.push("proxy_secret".to_string());
    }
    Ok(managed)
}

/// Sections holding a secret, and the keys naming a source the page never owns.
const SECRET_SECTIONS: [&str; 2] = ["ntfy", "github"];
const EXTERNAL_SOURCES: [&str; 4] = ["token_env", "env_file", "env_key", "token_command"];

fn strip_external_sources(table: &mut toml::Table) {
    for section in SECRET_SECTIONS {
        if let Some(toml::Value::Table(section)) = table.get_mut(section) {
            for source in EXTERNAL_SOURCES {
                section.remove(source);
            }
        }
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

/// Merges a settings-page change into a database overlay and validates the
/// result. Nothing is persisted unless the candidate still loads.
pub fn merged_overlay(path: &Path, current: &toml::Table, change: toml::Table) -> Result<toml::Table> {
    let mut overlay = current.clone();
    merge(&mut overlay, &change);
    for key in Config::bootstrap_keys() {
        overlay.remove(key);
    }
    Config::apply_overlay(path, &overlay)?;
    Ok(overlay)
}

pub fn parse_overlay(text: &str) -> Result<toml::Table> {
    Ok(toml::from_str(text).context("parsing stored settings")?)
}

pub fn overlay_text(overlay: &toml::Table) -> Result<String> {
    Ok(toml::to_string(overlay)?)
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
        // A multibyte unit is refused, never a panic on a char boundary.
        assert!(duration("10é").is_err());
        assert!(duration("é").is_err());
        // Absurd magnitudes overflow into an error, not a wrap or a panic.
        assert!(duration("999999999999999999d").is_err());
        assert!(duration("9223372036854775808s").is_err());
        assert_eq!(
            duration("9223372036854775807s").unwrap().as_secs(),
            i64::MAX as u64
        );
        assert_eq!(duration("0s").unwrap().as_secs(), 0);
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
        let overlay = merged_overlay(&path, &toml::Table::new(), change).unwrap();
        let config = Config::apply_overlay(&path, &overlay).unwrap();
        assert_eq!(config.update_at, None);
        assert_eq!(config.services["a/b"].lane, Some(Lane::Never));
        assert!(merged_overlay(&path, &overlay, toml::from_str("min_age = \"soon\"").unwrap()).is_err());
        // Bootstrap keys in an overlay are dropped, never honoured.
        let overlay = merged_overlay(&path, &overlay, toml::from_str("listen = \"0.0.0.0:1\"").unwrap()).unwrap();
        assert_eq!(Config::apply_overlay(&path, &overlay).unwrap().listen, "127.0.0.1:7430");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn secret_sources_stay_in_the_file() {
        let dir = std::env::temp_dir().join(format!("dozy-sources-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dozy.toml");
        std::fs::write(&path, "update_at = \"06:00\"\n[ntfy]\nurl = \"http://n\"\ntopic = \"t\"\ntoken_command = [\"print-token\"]\n").unwrap();
        let mut overlay = Config::import_overlay(&path).unwrap();
        assert!(!overlay["ntfy"].as_table().unwrap().contains_key("token_command"));
        overlay["ntfy"].as_table_mut().unwrap().insert("token_file".into(), "/old".into());
        let token = Config::apply_overlay(&path, &overlay).unwrap().ntfy.unwrap().token;
        assert!(token.token_command.is_some() && token.token_file.is_none());
        // Removed from the file, removed for good; other file values no longer apply.
        std::fs::write(&path, "update_at = \"09:00\"\n").unwrap();
        let config = Config::apply_overlay(&path, &overlay).unwrap();
        assert_eq!(config.update_at.as_deref(), Some("06:00"));
        assert!(config.ntfy.unwrap().token.token_command.is_none());
        assert_eq!(Config::load(&path).unwrap().update_at, None);
        // An emptied ntfy table, left when the environment supplies both values, loads.
        let change = toml::from_str("[ntfy]").unwrap();
        assert!(merged_overlay(&path, &toml::Table::new(), change).unwrap().contains_key("ntfy"));
        std::fs::write(&path, "stack_dir = \"/typo\"\n").unwrap();
        assert!(Config::load(&path).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
