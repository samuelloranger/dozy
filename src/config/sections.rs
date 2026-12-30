//! The tables of `dozy.toml`, and where secrets are read from.

use crate::policy::Lane;
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use std::path::PathBuf;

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
    #[serde(default)]
    pub url: String,
    #[serde(default)]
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
    /// A source outside the Settings page (environment, env file or command)
    /// wins over a token rotated in the UI; the page shows a badge instead.
    pub fn managed_externally(&self) -> bool {
        self.token_env.is_some() || self.env_file.is_some() || self.token_command.is_some()
    }

    pub fn is_set(&self) -> bool {
        self.managed_externally() || self.token_file.is_some()
    }

    pub fn read(&self) -> Result<Option<String>> {
        let value = if let Some(name) = &self.token_env {
            Some(std::env::var(name).with_context(|| format!("environment variable {name}"))?)
        } else if let Some(path) = &self.token_file {
            Some(super::secrets::read_secret_file(path)?)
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
    /// Explicit per-service opt-in to automatic rollback when post-update
    /// verification recommends it (#19). Default off; a stateful service
    /// never rolls back automatically even when this is on.
    #[serde(default)]
    pub auto_rollback: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_file_values_are_read_without_quotes() {
        assert_eq!(env_value("A=1\nTOKEN=\"abc\"\n", "TOKEN").as_deref(), Some("abc"));
        assert_eq!(env_value("A=1", "TOKEN"), None);
    }
}
