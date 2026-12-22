//! SQLite state. Every change of status is written before anything is announced.

use crate::docker::Container;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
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
CREATE TABLE IF NOT EXISTS new_tags (
  key TEXT PRIMARY KEY, current TEXT NOT NULL, latest TEXT NOT NULL, seen_at INTEGER NOT NULL, announced INTEGER NOT NULL DEFAULT 0);
";

#[derive(Debug, Clone, Default)]
pub struct Update {
    pub id: i64,
    pub key: String,
    pub image_ref: String,
    pub from_image: String,
    pub to_image: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub from_revision: Option<String>,
    pub to_revision: Option<String>,
    pub source: Option<String>,
    pub applied_at: i64,
    pub detected_at: i64,
    pub status: String,
    pub reason: Option<String>,
    pub stop_requested: bool,
    pub probe_failures: i64,
    pub probe_successes: i64,
    pub next_checkpoint: i64,
    pub decided_at: Option<i64>,
    pub log_excerpt: Option<String>,
    pub notes_url: Option<String>,
    pub notes_kind: Option<String>,
    pub summary: Option<String>,
    pub risk: Option<String>,
    pub breaking: Vec<String>,
    pub brain_error: Option<String>,
    pub attempts: i64,
    /// `observed` (someone else applied it), `dozy` or `deploy`.
    pub origin: String,
    pub target_digest: Option<String>,
    /// Why the last attempt to act on it did not go through.
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Deploy {
    pub name: String,
    pub at: i64,
    pub outcome: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewTag {
    pub key: String,
    pub current: String,
    pub latest: String,
}

impl Update {
    /// Waiting for the next run, not for the owner.
    pub fn scheduled(&self) -> bool {
        self.status == "pending" && matches!(self.reason.as_deref(), Some("found on request" | "maturing"))
    }

    /// Something that happened to a running service (as opposed to waiting, or a finished job).
    pub fn happened(&self) -> bool {
        !matches!(self.status.as_str(), "pending" | "held" | "done")
    }
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub position: i64,
    pub at: i64,
    pub result: String,
    pub restarts: Option<i64>,
    pub health: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Known {
    pub key: String,
    pub image_id: String,
    pub version: Option<String>,
    pub revision: Option<String>,
    pub source: Option<String>,
    pub health: String,
    pub state: String,
    pub image_ref: String,
}

const UPDATE_COLUMNS: &str = "id, key, image_ref, from_image, to_image, from_version, to_version, from_revision, \
  to_revision, source, applied_at, detected_at, status, reason, stop_requested, probe_failures, probe_successes, \
  next_checkpoint, decided_at, log_excerpt, notes_url, notes_kind, summary, risk, breaking, brain_error, attempts, \
  origin, target_digest, last_error";

fn update_row(r: &Row) -> rusqlite::Result<Update> {
    let breaking: Option<String> = r.get(24)?;
    Ok(Update {
        id: r.get(0)?, key: r.get(1)?, image_ref: r.get(2)?, from_image: r.get(3)?, to_image: r.get(4)?,
        from_version: r.get(5)?, to_version: r.get(6)?, from_revision: r.get(7)?, to_revision: r.get(8)?,
        source: r.get(9)?, applied_at: r.get(10)?, detected_at: r.get(11)?, status: r.get(12)?, reason: r.get(13)?,
        stop_requested: r.get(14)?, probe_failures: r.get(15)?, probe_successes: r.get(16)?,
        next_checkpoint: r.get(17)?, decided_at: r.get(18)?, log_excerpt: r.get(19)?, notes_url: r.get(20)?,
        notes_kind: r.get(21)?, summary: r.get(22)?, risk: r.get(23)?,
        breaking: breaking.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        brain_error: r.get(25)?, attempts: r.get(26)?, origin: r.get(27)?, target_digest: r.get(28)?, last_error: r.get(29)?,
    })
}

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

    pub fn known(&self) -> Result<Vec<Known>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT key, image_id, version, revision, source, health, state, image_ref FROM services ORDER BY key",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Known {
                key: r.get(0)?, image_id: r.get(1)?, version: r.get(2)?, revision: r.get(3)?, source: r.get(4)?,
                health: r.get(5)?, state: r.get(6)?, image_ref: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_service(&self, c: &Container, now: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO services (key, name, image_id, image_ref, version, revision, source, health, state, seen_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(key) DO UPDATE SET name=?2, image_id=?3, image_ref=?4, version=?5, revision=?6, source=?7,
               health=?8, state=?9, seen_at=?10",
            params![c.key(), c.name, c.image_id, c.image_ref, c.version, c.revision, c.source, c.health, c.state, now],
        )?;
        Ok(())
    }

    /// Records an image change. A watch still running on the same service is superseded.
    pub fn add_update(&self, old: &Known, new: &Container, applied_at: i64, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute(
            "UPDATE updates SET status='superseded', decided_at=?2 WHERE key=?1 AND status IN ('watching','pending')",
            params![new.key(), now],
        )?;
        db.execute(
            "INSERT INTO updates (key, image_ref, from_image, to_image, from_version, to_version, from_revision,
               to_revision, source, applied_at, detected_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                new.key(), new.image_ref, old.image_id, new.image_id, old.version, new.version, old.revision,
                new.revision, new.source, applied_at, now
            ],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// A new image Dozy fetched but has not applied. It replaces an older one still waiting.
    pub fn add_pending(&self, u: &Update, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute("DELETE FROM updates WHERE key=?1 AND status='pending'", [&u.key])?;
        db.execute(
            "INSERT INTO updates (key, image_ref, from_image, to_image, from_version, to_version, from_revision,
               to_revision, source, applied_at, detected_at, status, origin, target_digest)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,'pending','dozy',?11)",
            params![
                u.key, u.image_ref, u.from_image, u.to_image, u.from_version, u.to_version, u.from_revision,
                u.to_revision, u.source, now, u.target_digest
            ],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// Moves an update to a status outside the watch: held, applying, rolled back…
    pub fn set_status(&self, id: i64, status: &str, reason: Option<&str>, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status=?2, reason=?3, decided_at=?4 WHERE id=?1",
            params![id, status, reason, now],
        )?;
        Ok(())
    }

    /// The watch starts when Dozy applies, not when the image was fetched.
    pub fn start_watch(&self, id: i64, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status='watching', reason=NULL, decided_at=NULL, applied_at=?2, detected_at=?2,
               next_checkpoint=0, stop_requested=0, probe_failures=0, probe_successes=0 WHERE id=?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// The update of this service that waits for a decision, if any.
    pub fn pending_for(&self, key: &str) -> Result<Option<Update>> {
        Ok(self.query("WHERE key=?1 AND status='pending' ORDER BY id DESC LIMIT 1", [key])?.into_iter().next())
    }

    /// Where the project lives, kept so that an interrupted change can be finished or undone
    /// even if the container is gone.
    pub fn start_applying(&self, id: i64, project: &str, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status='applying', reason=NULL, last_error=NULL, decided_at=?3, project=?2 WHERE id=?1",
            params![id, project, now],
        )?;
        Ok(())
    }

    pub fn project_of(&self, id: i64) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT project FROM updates WHERE id=?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    pub fn set_error(&self, id: i64, error: &str) -> Result<()> {
        self.db().execute("UPDATE updates SET last_error=?2 WHERE id=?1", params![id, error])?;
        Ok(())
    }

    pub fn deploy_started(&self, name: &str, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute("INSERT INTO deploys (name, at) VALUES (?1,?2)", params![name, now])?;
        Ok(db.last_insert_rowid())
    }

    pub fn deploy_finished(&self, id: i64, outcome: &str, detail: &str, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE deploys SET finished_at=?2, outcome=?3, detail=?4 WHERE id=?1",
            params![id, now, outcome, detail],
        )?;
        Ok(())
    }

    pub fn deploys(&self, since: i64) -> Result<Vec<Deploy>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT name, at, outcome, detail FROM deploys WHERE at>=?1 ORDER BY at DESC LIMIT 50")?;
        let rows = statement.query_map([since], |r| {
            Ok(Deploy { name: r.get(0)?, at: r.get(1)?, outcome: r.get(2)?, detail: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remembers a newer version tag; a different one is announced again.
    pub fn set_new_tag(&self, tag: &NewTag, now: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO new_tags (key, current, latest, seen_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(key) DO UPDATE SET current=?2, seen_at=?4,
               announced=CASE WHEN latest=?3 THEN announced ELSE 0 END, latest=?3",
            params![tag.key, tag.current, tag.latest, now],
        )?;
        Ok(())
    }

    pub fn clear_new_tag(&self, key: &str) -> Result<()> {
        self.db().execute("DELETE FROM new_tags WHERE key=?1", [key])?;
        Ok(())
    }

    pub fn new_tags(&self, unannounced_only: bool) -> Result<Vec<NewTag>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT key, current, latest FROM new_tags WHERE announced=0 OR ?1=0 ORDER BY key")?;
        let rows = statement
            .query_map([unannounced_only], |r| Ok(NewTag { key: r.get(0)?, current: r.get(1)?, latest: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn tags_announced(&self) -> Result<()> {
        self.db().execute("UPDATE new_tags SET announced=1", [])?;
        Ok(())
    }

    /// Left behind by a process that died while applying.
    pub fn applying(&self) -> Result<Vec<Update>> {
        self.query("WHERE status='applying'", [])
    }

    pub fn waiting(&self) -> Result<Vec<Update>> {
        self.query("WHERE status IN ('pending','held') ORDER BY id DESC", [])
    }

    /// Images that were refused or rolled back: never proposed again on their own.
    pub fn is_refused(&self, key: &str, image_id: &str) -> Result<bool> {
        let found: i64 = self.db().query_row(
            "SELECT count(*) FROM updates WHERE key=?1 AND to_image=?2 AND status IN ('held','rolled_back')",
            params![key, image_id],
            |r| r.get(0),
        )?;
        Ok(found > 0)
    }

    fn query(&self, clause: &str, args: impl rusqlite::Params) -> Result<Vec<Update>> {
        let db = self.db();
        let mut statement = db.prepare(&format!("SELECT {UPDATE_COLUMNS} FROM updates {clause}"))?;
        let rows = statement.query_map(args, update_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn watching(&self) -> Result<Vec<Update>> {
        self.query("WHERE status='watching' ORDER BY applied_at", [])
    }

    pub fn since(&self, at: i64) -> Result<Vec<Update>> {
        self.query("WHERE applied_at>=?1 OR status='watching' OR decided_at>=?1 ORDER BY applied_at DESC", [at])
    }

    pub fn update(&self, id: i64) -> Result<Option<Update>> {
        Ok(self.query("WHERE id=?1", [id])?.into_iter().next())
    }

    pub fn to_enrich(&self, limit: i64) -> Result<Vec<Update>> {
        // A pending row without a reason is being handled by the update run: leave it to it.
        self.query(
            "WHERE enriched=0 AND NOT (status='pending' AND reason IS NULL) ORDER BY applied_at DESC LIMIT ?1",
            [limit],
        )
    }

    pub fn save_watch(&self, u: &Update) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status=?2, reason=?3, stop_requested=?4, probe_failures=?5, probe_successes=?6,
               next_checkpoint=?7, decided_at=?8, log_excerpt=?9 WHERE id=?1 AND status='watching'",
            params![
                u.id, u.status, u.reason, u.stop_requested, u.probe_failures, u.probe_successes, u.next_checkpoint,
                u.decided_at, u.log_excerpt
            ],
        )?;
        Ok(())
    }

    pub fn save_enrichment(&self, u: &Update, done: bool) -> Result<()> {
        let breaking = serde_json::to_string(&u.breaking)?;
        self.db().execute(
            "UPDATE updates SET notes_url=?2, notes_kind=?3, summary=?4, risk=?5, breaking=?6, brain_error=?7,
               attempts=?8, enriched=?9 WHERE id=?1",
            params![u.id, u.notes_url, u.notes_kind, u.summary, u.risk, breaking, u.brain_error, u.attempts, done],
        )?;
        Ok(())
    }

    pub fn add_checkpoint(&self, update_id: i64, c: &Checkpoint) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO checkpoints (update_id, position, at, result, restarts, health)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![update_id, c.position, c.at, c.result, c.restarts, c.health],
        )?;
        Ok(())
    }

    pub fn checkpoints(&self, update_id: i64) -> Result<Vec<Checkpoint>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT position, at, result, restarts, health FROM checkpoints WHERE update_id=?1 ORDER BY position",
        )?;
        let rows = statement.query_map([update_id], |r| {
            Ok(Checkpoint { position: r.get(0)?, at: r.get(1)?, result: r.get(2)?, restarts: r.get(3)?, health: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_samples(&self, samples: &[(String, i64, f64)], now: i64) -> Result<()> {
        let db = self.db();
        for (key, memory, cpu) in samples {
            db.execute("INSERT INTO samples VALUES (?1,?2,?3,?4)", params![key, now, memory, cpu])?;
        }
        // shortcut: a week of raw samples is enough to calibrate thresholds; aggregate if they get used longer.
        db.execute("DELETE FROM samples WHERE at < ?1", [now - 7 * 86400])?;
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT v FROM meta WHERE k=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute("INSERT INTO meta VALUES (?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", params![key, value])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_being_applied_is_summarized_by_one_side_only() {
        let path = std::env::temp_dir().join(format!("dozy-store-{}.db", std::process::id()));
        let store = Store::open(&path).unwrap();
        let id = store.add_pending(&Update { key: "p/s".into(), ..Default::default() }, 1).unwrap();
        assert!(store.to_enrich(5).unwrap().is_empty());
        store.set_status(id, "pending", Some("major version"), 2).unwrap();
        assert_eq!(store.to_enrich(5).unwrap().len(), 1);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
