//! Everything around the updates: services, deploys, newer tags, checkpoints, samples.

use super::Store;
use super::model::{Checkpoint, Deploy, Known, NewTag, Source};
use crate::docker::Container;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Store {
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

    /// Drops services not seen since `before`, with their tag notices. Returns their keys.
    pub fn forget_unseen(&self, before: i64) -> Result<Vec<String>> {
        let db = self.db();
        let gone = db
            .prepare("SELECT key FROM services WHERE seen_at < ?1")?
            .query_map([before], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        for key in &gone {
            db.execute("DELETE FROM services WHERE key=?1", [key])?;
            db.execute("DELETE FROM new_tags WHERE key=?1", [key])?;
            db.execute("DELETE FROM sources WHERE key=?1", [key])?;
        }
        if !gone.is_empty() {
            self.changed();
        }
        Ok(gone)
    }

    pub fn source(&self, key: &str) -> Result<Option<Source>> {
        let db = self.db();
        let row = db.query_row("SELECT image_id, kind, repo, checked_at FROM sources WHERE key=?1", [key], |r| {
            Ok(Source { image_id: r.get(0)?, kind: r.get(1)?, repo: r.get(2)?, checked_at: r.get(3)? })
        });
        Ok(row.optional()?)
    }

    pub fn save_source(&self, key: &str, s: &Source) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO sources (key, image_id, kind, repo, checked_at) VALUES (?1,?2,?3,?4,?5)",
            params![key, s.image_id, s.kind, s.repo, s.checked_at],
        )?;
        self.changed();
        Ok(())
    }

    pub fn save_service(&self, c: &Container, now: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO services (key, name, image_id, image_ref, version, revision, source, health, state, seen_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(key) DO UPDATE SET name=?2, image_id=?3, image_ref=?4, version=?5, revision=?6, source=?7,
               health=?8, state=?9, seen_at=?10",
            params![c.key(), c.name, c.image_id, c.image_ref, c.version, c.revision, c.source, c.health, c.state, now],
        )?;
        self.changed();
        Ok(())
    }

    pub fn deploy_started(&self, name: &str, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute("INSERT INTO deploys (name, at) VALUES (?1,?2)", params![name, now])?;
        self.changed();
        Ok(db.last_insert_rowid())
    }

    pub fn deploy_finished(&self, id: i64, outcome: &str, detail: &str, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE deploys SET finished_at=?2, outcome=?3, detail=?4 WHERE id=?1",
            params![id, now, outcome, detail],
        )?;
        self.changed();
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
        self.changed();
        Ok(())
    }

    pub fn clear_new_tag(&self, key: &str) -> Result<()> {
        self.db().execute("DELETE FROM new_tags WHERE key=?1", [key])?;
        self.changed();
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
        self.changed();
        Ok(())
    }

    pub fn add_checkpoint(&self, update_id: i64, c: &Checkpoint) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO checkpoints (update_id, position, at, result, restarts, health)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![update_id, c.position, c.at, c.result, c.restarts, c.health],
        )?;
        self.changed();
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
        self.changed();
        Ok(())
    }
}
