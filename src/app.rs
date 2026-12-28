//! What every part of Dozy shares.

use crate::config::{Brain, Config};
use crate::store::Store;
use anyhow::{Context, Result, anyhow};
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
    /// What the reverse proxy must send along with the login header.
    pub proxy_secret: Option<String>,
    /// One summary at a time: each one starts a few hundred megabytes of model client.
    pub summarizing: tokio::sync::Mutex<()>,
    /// One look for new images at a time.
    pub running: tokio::sync::Mutex<()>,
    /// One manual bump at a time: pulling and recording a tag is short and serialized.
    pub bumping: tokio::sync::Mutex<()>,
    /// Checks started from the page that have not finished yet: a service key, or `*` for all.
    pub checking: std::sync::Mutex<HashSet<String>>,
    /// Updates waiting for their backup to finish, then being applied.
    pub backing_up: std::sync::Mutex<HashSet<i64>>,
    /// One run of the backup command at a time.
    pub backup_run: tokio::sync::Mutex<()>,
    /// Set when the process is asked to stop: nothing new starts.
    pub stopping: AtomicBool,
    /// Signalled by the settings page: stop cleanly and let the service manager start again.
    pub reload: tokio::sync::Notify,
    /// VAPID keys for Web Push, stable across restarts.
    pub vapid: crate::push::Vapid,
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
    crate::i18n::set_language(&config.language);
    let brain = Brain::load(&path.with_file_name("brain.toml"))?;
    let store = Store::open(&config.data_dir.join("dozy.db"))?;
    let vapid = crate::push::Vapid::load_or_create(&store)?;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(3)).build()?;
    // Configured but unreadable means refusing to start, never serving without it.
    let proxy_secret = match &config.proxy_secret {
        Some(secret) => Some(secret.read()?.ok_or_else(|| anyhow!("proxy_secret is configured but empty"))?),
        None => None,
    };
    Ok(App {
        config,
        brain,
        store,
        http,
        config_path: path,
        proxy_secret,
        summarizing: Default::default(),
        running: Default::default(),
        bumping: Default::default(),
        checking: Default::default(),
        backing_up: Default::default(),
        backup_run: Default::default(),
        stopping: AtomicBool::new(false),
        reload: Default::default(),
        vapid,
    })
}
