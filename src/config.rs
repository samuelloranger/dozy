//! `dozy.toml` (what to watch, where to notify) and `brain.toml` (who summarizes).

use crate::policy::Lane;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
    #[serde(default = "default_interval")]
    pub interval: String,
    #[serde(default = "default_checkpoints")]
    pub checkpoints: Vec<String>,
    #[serde(default = "default_digest_at")]
    pub digest_at: String,
    /// Language the summarizer writes in.
    #[serde(default = "default_language")]
    pub language: String,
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
    #[serde(default)]
    pub webhooks: Vec<Webhook>,
    #[serde(default)]
    pub services: HashMap<String, Service>,
}

/// A deploy trigger. Only the SHA-256 of the token is stored.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Webhook {
    pub name: String,
    pub token_sha256: String,
    pub project: String,
    /// Pulled and started in this order, with their dependencies (one-shot migrations run).
    pub services: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ntfy {
    pub url: String,
    pub topic: String,
    #[serde(flatten)]
    pub token: Secret,
}

/// Where a secret comes from. The value itself never sits in the config file.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Secret {
    pub token_env: Option<String>,
    pub token_file: Option<PathBuf>,
    /// A `KEY=value` file plus the key to read from it.
    pub env_file: Option<PathBuf>,
    pub env_key: Option<String>,
    /// A command printing the token, e.g. `["gh", "auth", "token"]`.
    pub token_command: Option<Vec<String>>,
}

impl Secret {
    pub fn read(&self) -> Result<Option<String>> {
        let value = if let Some(name) = &self.token_env {
            Some(std::env::var(name).with_context(|| format!("environment variable {name}"))?)
        } else if let Some(path) = &self.token_file {
            Some(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?)
        } else if let (Some(path), Some(key)) = (&self.env_file, &self.env_key) {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            Some(env_value(&text, key).ok_or_else(|| anyhow!("{key} not found in {}", path.display()))?)
        } else if let Some([program, args @ ..]) = self.token_command.as_deref() {
            let out = std::process::Command::new(program).args(args).output()?;
            if !out.status.success() {
                bail!("{program} failed");
            }
            Some(String::from_utf8(out.stdout)?)
        } else {
            None
        };
        Ok(value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
    }
}

fn env_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.trim().split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches(['"', '\'']).to_string())
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Github {
    #[serde(flatten)]
    pub token: Secret,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// HTTP address that must answer while an update is being watched.
    pub probe: Option<String>,
    /// `github:owner/repo`, when the image labels point elsewhere or nowhere.
    pub notes: Option<String>,
    #[serde(default)]
    pub ignore: bool,
    pub lane: Option<Lane>,
    /// Prefix, under `backup_dir`, of the dumps of this service's data. Declaring it makes the
    /// service stateful: no update without a fresh dump, no automatic rollback.
    pub backup: Option<String>,
    pub min_age: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Brain {
    #[serde(default)]
    pub backend: Backend,
    #[serde(default)]
    pub model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key_file: Option<PathBuf>,
    #[serde(default = "default_timeout")]
    pub timeout: String,
    #[serde(default = "default_max_input")]
    pub max_input_chars: usize,
    /// opencode only: path of the binary and of its data directory (credentials).
    pub opencode_bin: Option<PathBuf>,
    pub opencode_data_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    None,
    Openai,
    Opencode,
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
fn default_checkpoints() -> Vec<String> { ["10m", "1h", "6h", "24h"].map(String::from).to_vec() }
fn default_digest_at() -> String { "07:30".into() }
fn default_language() -> String { "en".into() }
fn default_timeout() -> String { "240s".into() }
fn default_max_input() -> usize { 60_000 }

pub fn duration(text: &str) -> Result<Duration> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.len().saturating_sub(1));
    let n: u64 = number.parse().with_context(|| format!("bad duration `{text}`"))?;
    let seconds = match unit {
        "s" => n,
        "m" => n * 60,
        "h" => n * 3600,
        "d" => n * 86400,
        _ => bail!("bad duration `{text}`: use s, m, h or d"),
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
        // An empty value from the settings page means "not set".
        config.update_at = config.update_at.filter(|v| !v.is_empty());
        for service in config.services.values_mut() {
            service.probe = service.probe.take().filter(|v| !v.is_empty());
            service.notes = service.notes.take().filter(|v| !v.is_empty());
        }
        duration(&config.min_age)?;
        for service in config.services.values() {
            if let Some(age) = &service.min_age {
                duration(age)?;
            }
            if let Some(probe) = &service.probe
                && !(probe.starts_with("http://") || probe.starts_with("https://"))
            {
                bail!("probe must be an http address");
            }
        }
        duration(&config.interval)?;
        config.checkpoint_seconds()?;
        duration(&config.backup_max_age)?;
        if let Some(at) = &config.update_at {
            chrono::NaiveTime::parse_from_str(at, "%H:%M").context("update_at must be HH:MM")?;
        }
        if config.services.values().any(|s| s.backup.is_some()) && config.backup_dir.is_none() {
            bail!("a service declares `backup` but `backup_dir` is not set");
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
            bail!("checkpoints must be a non-empty increasing list");
        }
        Ok(all)
    }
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

impl Brain {
    /// Checks and writes `brain.toml`.
    pub fn save(&self, path: &Path) -> Result<()> {
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, format!("# Written by Dozy's settings page.\n{}", toml::to_string(self)?))?;
        Brain::load(&temporary).inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })?;
        std::fs::rename(temporary, path)?;
        Ok(())
    }

    /// A missing file means no summaries: measurements and alerts still run.
    pub fn load(path: &Path) -> Result<Self> {
        let brain: Brain = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).context("parsing brain.toml")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Brain::default()),
            Err(e) => return Err(e.into()),
        };
        if brain.backend != Backend::None && brain.model.is_empty() {
            bail!("brain.toml: `model` is required");
        }
        if brain.backend == Backend::Openai && brain.base_url.is_none() {
            bail!("brain.toml: `base_url` is required for the openai backend");
        }
        duration(&brain.timeout)?;
        Ok(brain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration("10m").unwrap().as_secs(), 600);
        assert!(duration("10").is_err());
        assert!(duration("").is_err());
    }

    #[test]
    fn env_file_values_are_read_without_quotes() {
        assert_eq!(env_value("A=1\nTOKEN=\"abc\"\n", "TOKEN").as_deref(), Some("abc"));
        assert_eq!(env_value("A=1", "TOKEN"), None);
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

    #[test]
    fn brain_defaults_to_none() {
        let brain = Brain::load(Path::new("/nonexistent/brain.toml")).unwrap();
        assert_eq!(brain.backend, Backend::None);
    }
}
