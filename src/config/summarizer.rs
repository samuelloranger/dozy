//! `brain.toml`.

use super::duration;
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
    fn brain_defaults_to_none() {
        let brain = Brain::load(Path::new("/nonexistent/brain.toml")).unwrap();
        assert_eq!(brain.backend, Backend::None);
    }
}
