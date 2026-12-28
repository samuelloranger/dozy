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

/// Configuration only, database overlay included, without starting
/// anything. Used by `dozy self-update` so the CLI reads the same GitHub
/// token the Settings page rotated (encrypted file included).
pub fn load_config_only(path: &std::path::Path) -> Result<Config> {
    let bootstrap = Config::load(path)?;
    let db = bootstrap.data_dir.join("dozy.db");
    if !db.exists() {
        return Config::apply_overlay(path, &Config::import_overlay(path)?);
    }
    let store = Store::open(&db)?;
    let overlay = match store.setting("config_overlay")? {
        Some(text) => crate::config::parse_overlay(&text)?,
        None => Config::import_overlay(path)?,
    };
    Config::apply_overlay(path, &overlay)
}

/// The summarizer key older versions wrote in plaintext beside the database
/// moves under `secrets/`, encrypted, so one master key covers every secret.
fn migrate_llm_key(data_dir: &std::path::Path, store: &Store, overlay: &mut toml::Table) -> Result<()> {
    let old = data_dir.join("llm.key");
    if overlay.get("api_key_file").and_then(toml::Value::as_str) != old.to_str() || !old.exists() {
        return Ok(());
    }
    let new = data_dir.join("secrets").join("llm.key");
    crate::config::secrets::encrypt_to_file(&new, crate::config::secrets::read_secret_file(&old)?.trim())?;
    let new = new.to_str().context("the data directory is not UTF-8")?;
    overlay.insert("api_key_file".into(), new.into());
    // In this order, an interruption leaves a key that is still found.
    store.set_setting("brain_overlay", &crate::config::overlay_text(overlay)?)?;
    std::fs::remove_file(old)?;
    Ok(())
}

pub fn load(path: Option<PathBuf>) -> Result<App> {
    let path = match path {
        Some(path) => path,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".config/dozy/dozy.toml"),
    };
    // Bootstrap first (listen, data dir, proxy auth, backup command), then
    // the database overlay for everything the Settings page owns. On first
    // boot the existing files are imported into the overlay, then editable.
    let bootstrap = Config::load(&path)?;
    let store = Store::open(&bootstrap.data_dir.join("dozy.db"))?;
    let config_overlay = match store.setting("config_overlay")? {
        Some(text) => crate::config::parse_overlay(&text)?,
        None => {
            let overlay = Config::import_overlay(&path)?;
            store.set_setting("config_overlay", &crate::config::overlay_text(&overlay)?)?;
            overlay
        }
    };
    let config = Config::apply_overlay(&path, &config_overlay)?;
    crate::i18n::set_language(&config.language);
    let brain_path = path.with_file_name("brain.toml");
    let mut brain_overlay = match store.setting("brain_overlay")? {
        Some(text) => crate::config::parse_overlay(&text)?,
        None => {
            let overlay = Brain::import_overlay(&brain_path)?;
            store.set_setting("brain_overlay", &crate::config::overlay_text(&overlay)?)?;
            overlay
        }
    };
    migrate_llm_key(&config.data_dir, &store, &mut brain_overlay)?;
    let brain = Brain::apply_overlay(&brain_path, &brain_overlay)?;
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
