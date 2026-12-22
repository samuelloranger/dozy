//! What every part of Dozy shares.

use crate::config::{Brain, Config};
use crate::store::Store;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

pub struct App {
    pub config: Config,
    pub brain: Brain,
    pub store: Store,
    pub http: reqwest::Client,
    /// Where dozy.toml is, so that the settings page can write next to it.
    pub config_path: PathBuf,
    /// One look for new images at a time.
    pub running: tokio::sync::Mutex<()>,
    /// Updates waiting for their backup to finish, then being applied.
    pub backing_up: std::sync::Mutex<HashSet<i64>>,
    /// One run of the backup command at a time.
    pub backup_run: tokio::sync::Mutex<()>,
    /// Set when the process is asked to stop: nothing new starts.
    pub stopping: AtomicBool,
    /// Signalled by the settings page: stop cleanly and let the service manager start again.
    pub reload: tokio::sync::Notify,
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn load(path: Option<PathBuf>) -> Result<App> {
    let path = match path {
        Some(path) => path,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".config/dozy/dozy.toml"),
    };
    let config = Config::load(&path)?;
    let brain = Brain::load(&path.with_file_name("brain.toml"))?;
    let store = Store::open(&config.data_dir.join("dozy.db"))?;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(3)).build()?;
    Ok(App {
        config,
        brain,
        store,
        http,
        config_path: path,
        running: Default::default(),
        backing_up: Default::default(),
        backup_run: Default::default(),
        stopping: AtomicBool::new(false),
        reload: Default::default(),
    })
}
