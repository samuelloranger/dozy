//! SQLite state. Every change of status is written before anything is announced.

mod decisions;
mod defer;
mod model;
mod push;
mod records;
mod updates;

pub use decisions::{Actor, Decision, NewDecision, action};
pub use defer::Pin;
pub use model::{Checkpoint, Deploy, Known, NewTag, PushSubscription, Source, Update};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;
use tokio::sync::broadcast;

pub struct Store {
    db: Mutex<Connection>,
    /// Wakes every open page's event stream whenever something changed.
    changes: broadcast::Sender<()>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS services (
  key TEXT PRIMARY KEY, name TEXT NOT NULL, image_id TEXT NOT NULL, image_ref TEXT NOT NULL,
  version TEXT, revision TEXT, source TEXT, health TEXT NOT NULL, state TEXT NOT NULL, seen_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS updates (
  id INTEGER PRIMARY KEY, key TEXT NOT NULL, image_ref TEXT NOT NULL, from_image TEXT NOT NULL, to_image TEXT NOT NULL,
  from_version TEXT, to_version TEXT, from_revision TEXT, to_revision TEXT, source TEXT,
  applied_at INTEGER NOT NULL, detected_at INTEGER NOT NULL, status TEXT NOT NULL DEFAULT 'watching', reason TEXT,
  stop_requested INTEGER NOT NULL DEFAULT 0, probe_failures INTEGER NOT NULL DEFAULT 0,
  probe_successes INTEGER NOT NULL DEFAULT 0, next_checkpoint INTEGER NOT NULL DEFAULT 0,
  decided_at INTEGER, log_excerpt TEXT,
  notes_url TEXT, notes_kind TEXT, summary TEXT, risk TEXT, breaking TEXT, brain_error TEXT,
  attempts INTEGER NOT NULL DEFAULT 0, enriched INTEGER NOT NULL DEFAULT 0,
  verify_verdict TEXT, verify_reason TEXT, verify_evidence TEXT, verify_at INTEGER,
  verify_log_errors INTEGER, verify_window_seconds INTEGER,
  verify_recommend_rollback INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS checkpoints (
  update_id INTEGER NOT NULL, position INTEGER NOT NULL, at INTEGER NOT NULL, result TEXT NOT NULL,
  restarts INTEGER, health TEXT, PRIMARY KEY (update_id, position));
CREATE TABLE IF NOT EXISTS samples (key TEXT NOT NULL, at INTEGER NOT NULL, memory INTEGER NOT NULL, cpu REAL NOT NULL);
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS settings (k TEXT PRIMARY KEY, v TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS deploys (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, at INTEGER NOT NULL, finished_at INTEGER, outcome TEXT, detail TEXT);
CREATE TABLE IF NOT EXISTS sources (
  key TEXT PRIMARY KEY, image_id TEXT NOT NULL, kind TEXT NOT NULL, repo TEXT, checked_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS new_tags (
  key TEXT PRIMARY KEY, current TEXT NOT NULL, latest TEXT NOT NULL, seen_at INTEGER NOT NULL, announced INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS decisions (
  id INTEGER PRIMARY KEY, update_id INTEGER, service_key TEXT, action TEXT NOT NULL,
  actor TEXT NOT NULL, actor_name TEXT, reason TEXT,
  guards_overridden TEXT NOT NULL DEFAULT '[]', created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS decisions_update ON decisions (update_id, created_at);
CREATE INDEX IF NOT EXISTS decisions_created ON decisions (created_at);
CREATE TABLE IF NOT EXISTS service_pins (
  key TEXT PRIMARY KEY, until INTEGER NOT NULL, reason TEXT,
  created_at INTEGER NOT NULL, reminded_at INTEGER);
CREATE TABLE IF NOT EXISTS risk_cache (
  cache_key TEXT PRIMARY KEY, notes_kind TEXT, notes_url TEXT, summary TEXT, risk TEXT,
  breaking TEXT, risk_score INTEGER, risk_level TEXT, risk_reasons TEXT, risk_findings TEXT,
  summarized INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS push_subscriptions (
  endpoint TEXT PRIMARY KEY, p256dh TEXT NOT NULL, auth TEXT NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "wal")?;
        db.execute_batch(SCHEMA)?;
        // Columns added after the first release; "duplicate column" means they are already there.
        // Succeeds only once, on the upgrade that brings verification.
        let verification_is_new = db.execute("ALTER TABLE updates ADD COLUMN verify_at INTEGER", []).is_ok();
        for column in ["origin TEXT NOT NULL DEFAULT 'observed'", "target_digest TEXT", "project TEXT", "last_error TEXT", "to_ref TEXT", "defer_until INTEGER", "risk_score INTEGER", "risk_level TEXT", "risk_reasons TEXT", "risk_findings TEXT",
            "verify_verdict TEXT", "verify_reason TEXT", "verify_evidence TEXT",
            "verify_log_errors INTEGER", "verify_window_seconds INTEGER",
            "verify_recommend_rollback INTEGER NOT NULL DEFAULT 0"] {
            let _ = db.execute(&format!("ALTER TABLE updates ADD COLUMN {column}"), []);
        }
        // Updates already past the default window would all be judged at once,
        // against hours of logs.
        if verification_is_new {
            db.execute(
                "UPDATE updates SET verify_at=0 WHERE status='watching' AND applied_at < CAST(strftime('%s','now') AS INTEGER) - 600",
                [],
            )?;
        }
        // Updates that were already waiting when the rules arrived get read once.
        db.execute(
            "UPDATE updates SET enriched=0, attempts=0 WHERE risk_level IS NULL AND status IN ('pending','held','snoozed')",
            [],
        )?;
        let (changes, _) = broadcast::channel(64);
        Ok(Store { db: Mutex::new(db), changes })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Tells the open pages to read again. A missing receiver is not an error.
    pub(crate) fn changed(&self) {
        let _ = self.changes.send(());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT v FROM meta WHERE k=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute("INSERT INTO meta VALUES (?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", params![key, value])?;
        self.changed();
        Ok(())
    }

    /// Settings-page configuration, stored as TOML overlays. Secret values are
    /// never stored here: overlays only name a private token file or an
    /// environment source, and webhook entries only carry a token digest.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT v FROM settings WHERE k=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO settings VALUES (?1,?2,?3) ON CONFLICT(k) DO UPDATE SET v=?2, updated_at=?3",
            params![key, value, crate::now()],
        )?;
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_wakes_the_open_streams() {
        let path = std::env::temp_dir().join(format!("dozy-store-events-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let mut receiver = store.subscribe();
        assert!(matches!(receiver.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
        store.set_meta("k", "v").unwrap();
        assert!(matches!(receiver.try_recv(), Ok(())));
        assert!(matches!(receiver.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
