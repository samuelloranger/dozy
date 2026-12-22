//! `dozy.toml` (what to watch, where to notify) and `brain.toml` (who summarizes).

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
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
    #[serde(default)]
    pub services: HashMap<String, Service>,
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
}

#[derive(Debug, Clone, Default, Deserialize)]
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    None,
    Openai,
    Opencode,
}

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
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let config: Config = toml::from_str(&text).context("parsing dozy.toml")?;
        duration(&config.interval)?;
        config.checkpoint_seconds()?;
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

impl Brain {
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
    fn brain_defaults_to_none() {
        let brain = Brain::load(Path::new("/nonexistent/brain.toml")).unwrap();
        assert_eq!(brain.backend, Backend::None);
    }
}
