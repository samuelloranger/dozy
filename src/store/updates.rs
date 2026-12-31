//! The life of an update: recorded, waiting, applied, watched, decided.

use super::Store;
use super::model::{CachedRisk, Known, UPDATE_COLUMNS, Update, update_row};
use crate::docker::Container;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Store {
    /// Records an image change. A watch still running on the same service is superseded.
    pub fn add_update(&self, old: &Known, new: &Container, applied_at: i64, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute(
            "UPDATE updates SET status='superseded', decided_at=?2, defer_until=NULL WHERE key=?1 AND status IN ('watching','pending','snoozed')",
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
        self.changed();
        Ok(db.last_insert_rowid())
    }

    /// A new image Dozy fetched but has not applied. It replaces an older one still waiting.
    pub fn add_pending(&self, u: &Update, now: i64) -> Result<i64> {
        let db = self.db();
        // Its number can be given to the next one: its entries must not follow.
        db.execute(
            "UPDATE decisions SET update_id=NULL WHERE update_id IN (SELECT id FROM updates WHERE key=?1 AND status='pending')",
            [&u.key],
        )?;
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
        self.changed();
        Ok(db.last_insert_rowid())
    }

    /// A tag bump the owner asked for, waiting to be applied. It supersedes anything older on
    /// the same service, and keeps both references so a rollback can restore the compose file.
    pub fn add_bump(&self, u: &Update, now: i64) -> Result<i64> {
        let db = self.db();
        db.execute(
            "UPDATE updates SET status='superseded', decided_at=?2, defer_until=NULL WHERE key=?1 AND status IN ('watching','pending','held','snoozed')",
            params![u.key, now],
        )?;
        db.execute(
            "INSERT INTO updates (key, image_ref, to_ref, from_image, to_image, from_version, to_version, from_revision,
               to_revision, source, applied_at, detected_at, status, reason, origin, target_digest)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,'pending','asked by the owner','manual',?12)",
            params![
                u.key, u.image_ref, u.to_ref, u.from_image, u.to_image, u.from_version, u.to_version, u.from_revision,
                u.to_revision, u.source, now, u.target_digest
            ],
        )?;
        self.changed();
        Ok(db.last_insert_rowid())
    }

    /// Moves an update to a status outside the watch: held, applying, rolled back…
    pub fn set_status(&self, id: i64, status: &str, reason: Option<&str>, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status=?2, reason=?3, decided_at=?4 WHERE id=?1",
            params![id, status, reason, now],
        )?;
        self.changed();
        Ok(())
    }

    /// The watch starts when Dozy applies, not when the image was fetched.
    pub fn start_watch(&self, id: i64, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET status='watching', reason=NULL, decided_at=NULL, applied_at=?2, detected_at=?2,
               next_checkpoint=0, stop_requested=0, probe_failures=0, probe_successes=0,
               verify_verdict=NULL, verify_reason=NULL, verify_evidence=NULL, verify_at=NULL,
               verify_log_errors=NULL, verify_window_seconds=NULL, verify_recommend_rollback=0
             WHERE id=?1",
            params![id, now],
        )?;
        self.changed();
        Ok(())
    }

    /// The update of this service that waits for a decision, if any.
    pub fn pending_for(&self, key: &str) -> Result<Option<Update>> {
        Ok(self.query("WHERE key=?1 AND status='pending' ORDER BY id DESC LIMIT 1", [key])?.into_iter().next())
    }

    /// Where the project lives, kept so that an interrupted change can be finished or undone
    /// even if the container is gone.
    /// False when it no longer waits: skipped or snoozed while the apply was preparing.
    pub fn start_applying(&self, id: i64, project: &str, now: i64) -> Result<bool> {
        let claimed = self.db().execute(
            "UPDATE updates SET status='applying', reason=NULL, last_error=NULL, decided_at=?3, project=?2
             WHERE id=?1 AND status IN ('pending','held')",
            params![id, project, now],
        )?;
        self.changed();
        Ok(claimed > 0)
    }

    /// Records why it waits, unless someone decided otherwise while the notes were read.
    pub fn keep_waiting(&self, id: i64, reason: &str, now: i64) -> Result<bool> {
        let kept = self.db().execute(
            "UPDATE updates SET reason=?2, decided_at=?3 WHERE id=?1 AND status='pending'",
            params![id, reason, now],
        )?;
        self.changed();
        Ok(kept > 0)
    }

    pub fn project_of(&self, id: i64) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT project FROM updates WHERE id=?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    pub fn set_error(&self, id: i64, error: &str) -> Result<()> {
        self.db().execute("UPDATE updates SET last_error=?2 WHERE id=?1", params![id, error])?;
        self.changed();
        Ok(())
    }

    /// Left behind by a process that died while applying.
    pub fn applying(&self) -> Result<Vec<Update>> {
        self.query("WHERE status='applying'", [])
    }

    pub fn waiting(&self) -> Result<Vec<Update>> {
        self.query("WHERE status IN ('pending','held','snoozed') ORDER BY id DESC", [])
    }

    /// Deliberately deferred updates, however old: a skip is permanent until
    /// undone, so history must keep showing it past the usual week.
    pub fn deferred(&self) -> Result<Vec<Update>> {
        self.query("WHERE status IN ('snoozed','skipped') ORDER BY id DESC", [])
    }

    /// The snoozed row for this exact image, if the owner deferred it.
    pub fn snoozed_for(&self, key: &str, image_id: &str) -> Result<Option<Update>> {
        Ok(self
            .query("WHERE key=?1 AND to_image=?2 AND status='snoozed' ORDER BY id DESC LIMIT 1", params![key, image_id])?
            .into_iter()
            .next())
    }

    /// Images refused (held aside, skipped) or rolled back: never proposed
    /// again on their own. A newer image is a different row and is proposed
    /// normally; unskipping is the only way back for a skipped one.
    pub fn is_refused(&self, key: &str, image_id: &str) -> Result<bool> {
        let found: i64 = self.db().query_row(
            "SELECT count(*) FROM updates WHERE key=?1 AND to_image=?2 AND status IN ('held','skipped','rolled_back')",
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
               next_checkpoint=?7, decided_at=?8, log_excerpt=?9, verify_verdict=?10, verify_reason=?11,
               verify_evidence=?12, verify_at=?13, verify_log_errors=?14, verify_window_seconds=?15,
               verify_recommend_rollback=?16
             WHERE id=?1 AND status='watching'",
            params![
                u.id, u.status, u.reason, u.stop_requested, u.probe_failures, u.probe_successes, u.next_checkpoint,
                u.decided_at, u.log_excerpt, u.verify_verdict, u.verify_reason,
                serde_json::to_string(&u.verify_evidence)?, u.verify_at, u.verify_log_errors,
                u.verify_window_seconds, u.verify_recommend_rollback
            ],
        )?;
        self.changed();
        Ok(())
    }

    /// Persists only the verification verdict (#19), whatever the status:
    /// a failed apply and a rolled-back update keep their verdict in History.
    pub fn save_verification(&self, u: &Update) -> Result<()> {
        self.db().execute(
            "UPDATE updates SET verify_verdict=?2, verify_reason=?3, verify_evidence=?4, verify_at=?5,
               verify_log_errors=?6, verify_window_seconds=?7, verify_recommend_rollback=?8, log_excerpt=?9 WHERE id=?1",
            params![
                u.id, u.verify_verdict, u.verify_reason, serde_json::to_string(&u.verify_evidence)?,
                u.verify_at, u.verify_log_errors, u.verify_window_seconds, u.verify_recommend_rollback, u.log_excerpt
            ],
        )?;
        self.changed();
        Ok(())
    }

    /// Backfills versions or revisions found after the update was recorded. A changed
    /// version clears the enrichment so the notes are read for the right range.
    pub fn save_versions(&self, u: &Update) -> Result<bool> {
        let changed = self.db().execute(
            "UPDATE updates SET from_version=?2, to_version=?3, from_revision=?4, to_revision=?5,
               notes_url=NULL, notes_kind=NULL, summary=NULL, risk=NULL, breaking=NULL, brain_error=NULL,
               attempts=0, enriched=0, risk_score=NULL, risk_level=NULL, risk_reasons=NULL, risk_findings=NULL
             WHERE id=?1 AND status='pending' AND (
               from_version IS NOT ?2 OR to_version IS NOT ?3 OR from_revision IS NOT ?4 OR to_revision IS NOT ?5)",
            params![u.id, u.from_version, u.to_version, u.from_revision, u.to_revision],
        )?;
        self.changed();
        Ok(changed > 0)
    }

    pub fn save_enrichment(&self, u: &Update, done: bool) -> Result<()> {
        let breaking = serde_json::to_string(&u.breaking)?;
        let reasons = serde_json::to_string(&u.risk_reasons)?;
        let findings = serde_json::to_string(&u.risk_findings)?;
        self.db().execute(
            "UPDATE updates SET notes_url=?2, notes_kind=?3, summary=?4, risk=?5, breaking=?6, brain_error=?7,
               attempts=?8, enriched=?9, risk_score=?10, risk_level=?11, risk_reasons=?12, risk_findings=?13
             WHERE id=?1",
            params![
                u.id, u.notes_url, u.notes_kind, u.summary, u.risk, breaking, u.brain_error, u.attempts, done,
                u.risk_score, u.risk_level, reasons, findings
            ],
        )?;
        self.changed();
        Ok(())
    }

    /// The cached enrichment of this exact image, if a previous check of the
    /// same digest already read its notes (and maybe asked the summarizer).
    pub fn risk_cache(&self, cache_key: &str) -> Result<Option<CachedRisk>> {
        let row = self
            .db()
            .query_row(
                "SELECT notes_kind, notes_url, summary, risk, breaking, risk_score, risk_level,
                        risk_reasons, risk_findings, summarized
                 FROM risk_cache WHERE cache_key=?1",
                [cache_key],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, bool>(9)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(|(notes_kind, notes_url, summary, risk, breaking, score, level, reasons, findings, summarized)| {
            CachedRisk {
                notes_kind,
                notes_url,
                summary,
                risk,
                breaking: breaking.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                assessment: level.map(|level| crate::risk::Assessment {
                    score,
                    level: crate::risk::Level::parse(&level),
                    reasons: reasons.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                    findings: findings.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                }),
                summarized,
            }
        }))
    }

    pub fn save_risk_cache(&self, cache_key: &str, u: &Update, summarized: bool, now: i64) -> Result<()> {
        // A reading is only useful while its image can still come back.
        self.db().execute("DELETE FROM risk_cache WHERE created_at < ?1", [now - 90 * 86400])?;
        self.db().execute(
            "INSERT INTO risk_cache (cache_key, notes_kind, notes_url, summary, risk, breaking,
               risk_score, risk_level, risk_reasons, risk_findings, summarized, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(cache_key) DO UPDATE SET notes_kind=?2, notes_url=?3, summary=?4, risk=?5,
               breaking=?6, risk_score=?7, risk_level=?8, risk_reasons=?9, risk_findings=?10,
               summarized=?11, created_at=?12",
            params![
                cache_key, u.notes_kind, u.notes_url, u.summary, u.risk,
                serde_json::to_string(&u.breaking)?, u.risk_score, u.risk_level,
                serde_json::to_string(&u.risk_reasons)?, serde_json::to_string(&u.risk_findings)?,
                summarized, now
            ],
        )?;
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

    #[test]
    fn a_verification_verdict_round_trips_with_its_evidence() {
        let path = std::env::temp_dir().join(format!("dozy-verify-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let mut u = Update { key: "p/s".into(), ..Default::default() };
        u.id = store.add_pending(&u, 1).unwrap();
        store.start_watch(u.id, 100).unwrap();
        u.status = "watching".into();
        u.verify_verdict = Some("degraded".into());
        u.verify_reason = Some("log errors".into());
        u.verify_evidence = vec!["state:running".into(), "logs:errors:12".into()];
        u.verify_at = Some(700);
        u.verify_log_errors = Some(12);
        u.verify_window_seconds = Some(600);
        u.verify_recommend_rollback = true;
        store.save_watch(&u).unwrap();
        let saved = store.update(u.id).unwrap().unwrap();
        assert_eq!(saved.verify_verdict.as_deref(), Some("degraded"));
        assert_eq!(saved.verify_evidence, ["state:running", "logs:errors:12"]);
        assert_eq!(saved.verify_log_errors, Some(12));
        assert!(saved.rollback_recommended());
        // The verdict alone also keeps the log lines behind it: a rollback saves nothing else.
        u.log_excerpt = Some("ERROR: boom".into());
        store.save_verification(&u).unwrap();
        assert_eq!(store.update(u.id).unwrap().unwrap().log_excerpt.as_deref(), Some("ERROR: boom"));
        // A fresh watch clears the old verdict.
        store.start_watch(u.id, 2000).unwrap();
        assert!(store.update(u.id).unwrap().unwrap().verify_verdict.is_none());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn upgrading_does_not_judge_updates_that_were_already_old() {
        let path = std::env::temp_dir().join(format!("dozy-upgrade-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let id = store.add_pending(&Update { key: "p/s".into(), ..Default::default() }, 1).unwrap();
        store.start_watch(id, 100).unwrap();
        // The database as the previous release left it.
        for column in ["verify_verdict", "verify_reason", "verify_evidence", "verify_at", "verify_log_errors",
            "verify_window_seconds", "verify_recommend_rollback"] {
            store.db().execute(&format!("ALTER TABLE updates DROP COLUMN {column}"), []).unwrap();
        }
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(!store.update(id).unwrap().unwrap().verification_due());
        // A later apply of the same update is judged, and reopening changes nothing.
        store.start_watch(id, 100).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(store.update(id).unwrap().unwrap().verification_due());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn a_version_found_later_clears_the_empty_reading() {
        let path = std::env::temp_dir().join(format!("dozy-versions-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let mut u = Update { key: "p/s".into(), ..Default::default() };
        u.id = store.add_pending(&u, 1).unwrap();
        u.notes_kind = Some("none".into());
        u.set_risk(&crate::risk::Assessment::unknown("no_notes"));
        store.save_enrichment(&u, true).unwrap();
        u.from_version = Some("2.5.13".into());
        u.to_version = Some("2.5.14".into());
        assert!(store.save_versions(&u).unwrap());
        let saved = store.update(u.id).unwrap().unwrap();
        assert_eq!((saved.from_version.as_deref(), saved.to_version.as_deref()), (Some("2.5.13"), Some("2.5.14")));
        assert!(saved.notes_kind.is_none() && saved.risk_level.is_none() && saved.attempts == 0);
        assert!(!store.save_versions(&saved).unwrap());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn a_retry_that_reads_nothing_keeps_what_was_read() {
        let mut u = Update::default();
        u.set_risk(&crate::risk::analyze(&["- BREAKING: listen is gone."], None, None));
        u.set_risk(&crate::risk::Assessment::unknown("notes_unavailable"));
        assert_eq!((u.risk_level.as_deref(), u.risk_reasons[0].as_str()), (Some("high"), "breaking"));
    }

    #[test]
    fn the_risk_cache_round_trips_by_digest_and_the_score_is_saved() {
        let path = std::env::temp_dir().join(format!("dozy-risk-cache-{}.db", std::process::id()));
        let store = Store::open(&path).unwrap();
        let mut u = Update { key: "p/s".into(), to_image: "sha256:abc".into(), ..Default::default() };
        u.id = store.add_pending(&u, 1).unwrap();
        u.notes_kind = Some("releases".into());
        u.summary = Some("Renamed.".into());
        u.risk = Some("high".into());
        u.breaking = vec!["BREAKING: listen is gone.".into()];
        u.set_risk(&crate::risk::analyze(&["- BREAKING: listen is gone."], None, None));
        store.save_enrichment(&u, true).unwrap();
        store.save_risk_cache("sha256:abc|1.0.0|en", &u, true, 2).unwrap();
        let saved = store.update(u.id).unwrap().unwrap();
        assert_eq!(saved.risk_level.as_deref(), Some("high"));
        assert_eq!(saved.risk_assessment().reasons[0], "breaking");
        let cached = store.risk_cache("sha256:abc|1.0.0|en").unwrap().unwrap();
        assert!(cached.summarized);
        assert_eq!(cached.summary.as_deref(), Some("Renamed."));
        assert_eq!(cached.assessment.unwrap().level, crate::risk::Level::High);
        assert!(store.risk_cache("sha256:other|1.0.0|en").unwrap().is_none());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
