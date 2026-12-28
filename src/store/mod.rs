//! SQLite state. Every change of status is written before anything is announced.

mod model;
mod records;
mod updates;

pub use model::{Checkpoint, Deploy, Known, NewTag, Source, Update};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;

pub struct Store(Mutex<Connection>);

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
  attempts INTEGER NOT NULL DEFAULT 0, enriched INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS checkpoints (
  update_id INTEGER NOT NULL, position INTEGER NOT NULL, at INTEGER NOT NULL, result TEXT NOT NULL,
  restarts INTEGER, health TEXT, PRIMARY KEY (update_id, position));
CREATE TABLE IF NOT EXISTS samples (key TEXT NOT NULL, at INTEGER NOT NULL, memory INTEGER NOT NULL, cpu REAL NOT NULL);
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS deploys (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, at INTEGER NOT NULL, finished_at INTEGER, outcome TEXT, detail TEXT);
CREATE TABLE IF NOT EXISTS sources (
  key TEXT PRIMARY KEY, image_id TEXT NOT NULL, kind TEXT NOT NULL, repo TEXT, checked_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS new_tags (
  key TEXT PRIMARY KEY, current TEXT NOT NULL, latest TEXT NOT NULL, seen_at INTEGER NOT NULL, announced INTEGER NOT NULL DEFAULT 0);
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
        for column in ["origin TEXT NOT NULL DEFAULT 'observed'", "target_digest TEXT", "project TEXT", "last_error TEXT"] {
            let _ = db.execute(&format!("ALTER TABLE updates ADD COLUMN {column}"), []);
        }
        Ok(Store(Mutex::new(db)))
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT v FROM meta WHERE k=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute("INSERT INTO meta VALUES (?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", params![key, value])?;
        Ok(())
    }
}
