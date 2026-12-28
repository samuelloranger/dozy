//! `brain.toml`.

use super::duration;
use crate::i18n::s;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    /// Summarizer settings overridden by `DOZY_BRAIN_*` (environment > database).
    #[serde(skip)]
    pub managed_env: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    None,
    Openai,
    Opencode,
}

fn default_timeout() -> String { "240s".into() }
fn default_max_input() -> usize { 60_000 }

impl Brain {
    /// Paths/credentials of the opencode CLI stay in the bootstrap file; the
    /// page cannot point Dozy at another binary or credential store.
    pub fn bootstrap_keys() -> [&'static str; 2] {
        ["opencode_bin", "opencode_data_dir"]
    }

    pub fn file_table(path: &Path) -> Result<toml::Table> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(toml::from_str(&text).context("parsing brain.toml")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn import_overlay(path: &Path) -> Result<toml::Table> {
        let mut overlay = Self::file_table(path)?;
        for key in Self::bootstrap_keys() {
            overlay.remove(key);
        }
        Ok(overlay)
    }

    pub fn apply_overlay(path: &Path, overlay: &toml::Table) -> Result<Self> {
        let mut table = Self::file_table(path)?;
        let mut overlay = overlay.clone();
        for key in Self::bootstrap_keys() {
            overlay.remove(key);
        }
        for (key, value) in overlay {
            table.insert(key, value);
        }
        Self::from_table(table)
    }

    pub fn from_table(mut table: toml::Table) -> Result<Self> {
        let mut managed_env = Vec::new();
        for (env, field) in [
            ("DOZY_BRAIN_BACKEND", "backend"),
            ("DOZY_BRAIN_MODEL", "model"),
            ("DOZY_BRAIN_BASE_URL", "base_url"),
            ("DOZY_BRAIN_TIMEOUT", "timeout"),
        ] {
            if let Ok(value) = std::env::var(env) {
                table.insert(field.to_string(), toml::Value::from(value));
                managed_env.push(field.to_string());
            }
        }
        if let Ok(value) = std::env::var("DOZY_BRAIN_MAX_INPUT_CHARS") {
            let parsed: i64 = value.trim().parse().map_err(|_| anyhow::anyhow!("DOZY_BRAIN_MAX_INPUT_CHARS must be a number"))?;
            table.insert("max_input_chars".to_string(), toml::Value::from(parsed));
            managed_env.push("max_input_chars".to_string());
        }
        if std::env::var_os("DOZY_BRAIN_API_KEY").is_some() {
            table.insert("api_key_env".to_string(), toml::Value::from("DOZY_BRAIN_API_KEY"));
            table.remove("api_key_file");
            managed_env.push("api_key".to_string());
        }
        let mut brain: Brain = table.try_into().context("parsing brain.toml")?;
        brain.managed_env = managed_env;
        if brain.backend != Backend::None && brain.model.is_empty() {
            bail!("{}", s().err_model_required);
        }
        if brain.backend == Backend::Openai && brain.base_url.is_none() {
            bail!("{}", s().err_base_url_required);
        }
        duration(&brain.timeout)?;
        if brain.max_input_chars == 0 {
            bail!("max_input_chars must be positive");
        }
        Ok(brain)
    }

    /// A missing file means no summaries: measurements and alerts still run.
    pub fn load(path: &Path) -> Result<Self> {
        Self::from_table(Self::file_table(path)?)
    }

    /// The API key comes from the environment: it wins over the page.
    pub fn key_managed_externally(&self) -> bool {
        self.api_key_env.is_some()
    }

    pub fn key_is_set(&self) -> bool {
        self.api_key_env.is_some() || self.api_key_file.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brain_defaults_to_none() {
        let brain = Brain::load(Path::new("/nonexistent/brain.toml")).unwrap();
        assert_eq!(brain.backend, Backend::None);
    }
}
