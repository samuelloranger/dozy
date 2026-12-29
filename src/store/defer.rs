//! Deferring on purpose (issues #4-#6): a skipped version, a dated snooze,
//! and a service pin with a mandatory expiry. The state lives on the update
//! row (`skipped` / `snoozed` + `defer_until`) and in `service_pins`; every
//! transition here is claimed with a guarded UPDATE so two callers racing an
//! expiry journal it once. Journaling itself is the caller's job
//! (`crate::update::defer`), exactly like the other actions.

use super::Store;
use super::model::{UPDATE_COLUMNS, Update, update_row};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

/// A service held at its current version until a date. Expiry only removes
/// the pin; the configured lane is never touched.
#[derive(Debug, Clone)]
pub struct Pin {
    pub key: String,
    pub until: i64,
    pub reason: Option<String>,
    pub created_at: i64,
    pub reminded_at: Option<i64>,
}

fn pin_row(r: &rusqlite::Row) -> rusqlite::Result<Pin> {
    Ok(Pin { key: r.get(0)?, until: r.get(1)?, reason: r.get(2)?, created_at: r.get(3)?, reminded_at: r.get(4)? })
}

const PIN_COLUMNS: &str = "key, until, reason, created_at, reminded_at";

impl Store {
    /// Moves an update between defer states. Returns false when the row is
    /// no longer in one of `from` (someone else acted first).
    fn transition(&self, id: i64, from: &[&str], to: &str, reason: &str, defer_until: Option<i64>, now: i64) -> Result<bool> {
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE updates SET status=?1, reason=?2, defer_until=?3, decided_at=?4, last_error=NULL \
             WHERE id=?5 AND status IN ({marks})"
        );
        let mut args: Vec<rusqlite::types::Value> = vec![
            to.to_string().into(),
            reason.to_string().into(),
            defer_until.into(),
            now.into(),
            id.into(),
        ];
        args.extend(from.iter().map(|s| rusqlite::types::Value::from(s.to_string())));
        let changed = self.db().execute(&sql, rusqlite::params_from_iter(args))?;
        if changed > 0 {
            self.changed();
        }
        Ok(changed > 0)
    }

    /// Skip this version (#4): refused permanently, until unskipped.
    pub fn skip_update(&self, id: i64, now: i64) -> Result<bool> {
        self.transition(id, &["pending", "held", "snoozed"], "skipped", "skipped", None, now)
    }

    /// Undo a skip: proposed again as a plain pending update.
    pub fn unskip_update(&self, id: i64, now: i64) -> Result<bool> {
        self.transition(id, &["skipped"], "pending", "approval required", None, now)
    }

    /// Snooze until a date (#5): proposed again on its own at expiry.
    pub fn snooze_update(&self, id: i64, until: i64, now: i64) -> Result<bool> {
        self.transition(id, &["pending", "held", "snoozed"], "snoozed", "snoozed", Some(until), now)
    }

    /// Undo a snooze early (`reason` says whether the owner or the clock did).
    pub fn unsnooze_update(&self, id: i64, reason: &str, now: i64) -> Result<bool> {
        self.transition(id, &["snoozed"], "pending", reason, None, now)
    }

    /// Snoozes whose date has passed, claimed one by one. A snooze overtaken
    /// by a newer waiting update of the same service is superseded instead
    /// of resurrecting a stale proposal next to the new one.
    pub fn expire_snoozes(&self, now: i64) -> Result<Vec<(Update, bool)>> {
        let due = {
            let db = self.db();
            let mut stmt = db.prepare(&format!(
                "SELECT {UPDATE_COLUMNS} FROM updates WHERE status='snoozed' AND defer_until IS NOT NULL AND defer_until<=?1 ORDER BY id"
            ))?;
            let rows = stmt.query_map([now], update_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut expired = Vec::new();
        for u in due {
            // Applied, skipped or still waiting: whatever came after makes this one stale.
            let overtaken: bool = self.db().query_row(
                "SELECT EXISTS(SELECT 1 FROM updates WHERE key=?1 AND id>?2)",
                params![u.key, u.id],
                |r| r.get(0),
            )?;
            let claimed = if overtaken {
                self.transition(u.id, &["snoozed"], "superseded", "snooze expired", None, now)?
            } else {
                self.unsnooze_update(u.id, "snooze expired", now)?
            };
            if claimed {
                expired.push((u, overtaken));
            }
        }
        Ok(expired)
    }

    /// The pin in force for a service, if any. An expired row that nobody
    /// has swept yet does not count.
    pub fn pin_for(&self, key: &str, now: i64) -> Result<Option<Pin>> {
        Ok(self
            .db()
            .query_row(
                &format!("SELECT {PIN_COLUMNS} FROM service_pins WHERE key=?1 AND until>?2"),
                params![key, now],
                pin_row,
            )
            .optional()?)
    }

    /// Every pin still in force, soonest expiry first.
    pub fn pins(&self, now: i64) -> Result<Vec<Pin>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!("SELECT {PIN_COLUMNS} FROM service_pins WHERE until>?1 ORDER BY until, key"))?;
        let rows = stmt.query_map([now], pin_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Pins or re-pins a service (#6). Re-pinning resets the reminder.
    pub fn set_pin(&self, key: &str, until: i64, reason: Option<&str>, now: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO service_pins (key, until, reason, created_at, reminded_at) VALUES (?1,?2,?3,?4,NULL)
             ON CONFLICT(key) DO UPDATE SET until=?2, reason=?3, created_at=?4, reminded_at=NULL",
            params![key, until, reason, now],
        )?;
        self.changed();
        Ok(())
    }

    /// Removes a pin, returning what was there. `None` when there was none
    /// (or another caller removed it first).
    pub fn clear_pin(&self, key: &str) -> Result<Option<Pin>> {
        let pin = self
            .db()
            .query_row(&format!("SELECT {PIN_COLUMNS} FROM service_pins WHERE key=?1"), [key], pin_row)
            .optional()?;
        let Some(pin) = pin else { return Ok(None) };
        let changed = self.db().execute(
            "DELETE FROM service_pins WHERE key=?1 AND until=?2 AND created_at=?3",
            params![key, pin.until, pin.created_at],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.changed();
        Ok(Some(pin))
    }

    /// Pins whose date has passed, claimed one by one. Expiry never changes
    /// the lane: the row simply goes away.
    pub fn expire_pins(&self, now: i64) -> Result<Vec<Pin>> {
        let due = {
            let db = self.db();
            let mut stmt = db.prepare(&format!("SELECT {PIN_COLUMNS} FROM service_pins WHERE until<=?1 ORDER BY until, key"))?;
            let rows = stmt.query_map([now], pin_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut expired = Vec::new();
        for pin in due {
            let changed = self.db().execute(
                "DELETE FROM service_pins WHERE key=?1 AND until=?2 AND created_at=?3 AND until<=?4",
                params![pin.key, pin.until, pin.created_at, now],
            )?;
            if changed > 0 {
                self.changed();
                expired.push(pin);
            }
        }
        Ok(expired)
    }

    /// Pins expiring within `within` seconds that have not been reminded yet.
    pub fn pins_to_remind(&self, now: i64, within: i64) -> Result<Vec<Pin>> {
        let db = self.db();
        let mut stmt = db.prepare(&format!(
            "SELECT {PIN_COLUMNS} FROM service_pins WHERE until>?1 AND until<=?2 AND reminded_at IS NULL ORDER BY until, key"
        ))?;
        let rows = stmt.query_map(params![now, now + within], pin_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn mark_pin_reminded(&self, pin: &Pin, now: i64) -> Result<()> {
        self.db().execute(
            "UPDATE service_pins SET reminded_at=?3 WHERE key=?1 AND until=?2 AND reminded_at IS NULL",
            params![pin.key, pin.until, now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Update;
    use super::*;

    // One file per test: they run side by side.
    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("dozy-defer-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Store::open(&path).unwrap(), path)
    }

    fn pending(store: &Store, key: &str, image: &str, at: i64) -> i64 {
        store
            .add_pending(&Update { key: key.into(), to_image: image.into(), ..Default::default() }, at)
            .unwrap()
    }

    #[test]
    fn a_skip_refuses_that_image_until_unskipped() {
        let (store, path) = store("skip");
        let id = pending(&store, "shop/web", "sha256:new", 10);
        assert!(store.skip_update(id, 20).unwrap());
        assert!(!store.skip_update(id, 21).unwrap(), "already skipped");
        assert!(store.is_refused("shop/web", "sha256:new").unwrap());
        assert!(!store.is_refused("shop/web", "sha256:newer").unwrap(), "a newer version is proposed normally");
        assert_eq!(store.deferred().unwrap().len(), 1);
        assert!(store.unskip_update(id, 30).unwrap());
        assert!(!store.is_refused("shop/web", "sha256:new").unwrap());
        assert_eq!(store.update(id).unwrap().unwrap().status, "pending");
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_snooze_expires_back_to_pending_exactly_once() {
        let (store, path) = store("snooze");
        let id = pending(&store, "shop/web", "sha256:new", 10);
        assert!(store.snooze_update(id, 100, 20).unwrap());
        assert_eq!(store.update(id).unwrap().unwrap().defer_until, Some(100));
        assert!(store.snoozed_for("shop/web", "sha256:new").unwrap().is_some());
        assert!(store.expire_snoozes(99).unwrap().is_empty(), "not yet");
        let expired = store.expire_snoozes(100).unwrap();
        assert_eq!(expired.len(), 1);
        assert!(!expired[0].1, "proposed again, not superseded");
        assert!(store.expire_snoozes(101).unwrap().is_empty(), "claimed once");
        let u = store.update(id).unwrap().unwrap();
        assert_eq!((u.status.as_str(), u.defer_until), ("pending", None));
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_snooze_overtaken_by_a_newer_update_is_superseded() {
        let (store, path) = store("overtaken");
        let old = pending(&store, "shop/web", "sha256:old", 10);
        assert!(store.snooze_update(old, 100, 20).unwrap());
        let _newer = pending(&store, "shop/web", "sha256:newer", 30);
        let expired = store.expire_snoozes(100).unwrap();
        assert_eq!(expired.len(), 1);
        assert!(expired[0].1, "superseded by the newer waiting update");
        assert_eq!(store.update(old).unwrap().unwrap().status, "superseded");
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_pin_expires_without_a_lane_and_reminds_once() {
        let (store, path) = store("pin");
        store.set_pin("shop/web", 1000, Some("freeze"), 10).unwrap();
        assert_eq!(store.pin_for("shop/web", 999).unwrap().unwrap().reason.as_deref(), Some("freeze"));
        assert!(store.pin_for("shop/web", 1000).unwrap().is_none(), "expired rows do not count");
        assert_eq!(store.pins_to_remind(500, 7 * 86400).unwrap().len(), 1);
        let pin = store.pin_for("shop/web", 500).unwrap().unwrap();
        store.mark_pin_reminded(&pin, 500).unwrap();
        assert!(store.pins_to_remind(501, 7 * 86400).unwrap().is_empty());
        // Re-pinning resets the reminder and moves the date.
        store.set_pin("shop/web", 2000, None, 600).unwrap();
        assert_eq!(store.pins(600).unwrap()[0].until, 2000);
        assert!(store.expire_pins(1999).unwrap().is_empty());
        assert_eq!(store.expire_pins(2000).unwrap().len(), 1);
        assert!(store.expire_pins(2001).unwrap().is_empty(), "claimed once");
        assert!(store.clear_pin("shop/web").unwrap().is_none());
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn what_was_deferred_meanwhile_is_not_undone() {
        let (store, path) = store("race");
        let id = pending(&store, "shop/web", "sha256:new", 10);
        assert!(store.keep_waiting(id, "maturing", 11).unwrap());
        assert!(store.skip_update(id, 20).unwrap());
        // A check that was still reading the notes, then an apply that was still preparing.
        assert!(!store.keep_waiting(id, "maturing", 21).unwrap());
        assert!(!store.start_applying(id, "{}", 22).unwrap());
        assert_eq!(store.update(id).unwrap().unwrap().status, "skipped");
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_snooze_overtaken_by_a_skipped_update_stays_down() {
        let (store, path) = store("skipped-newer");
        let old = pending(&store, "shop/web", "sha256:old", 10);
        assert!(store.snooze_update(old, 100, 20).unwrap());
        let newer = pending(&store, "shop/web", "sha256:newer", 30);
        assert!(store.skip_update(newer, 40).unwrap());
        assert!(store.expire_snoozes(100).unwrap()[0].1);
        assert_eq!(store.update(old).unwrap().unwrap().status, "superseded");
        drop(store);
        let _ = std::fs::remove_file(&path);
    }
}
