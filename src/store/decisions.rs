//! The decisions audit trail: who applied, held or rolled back, when, why,
//! and which guards were overridden. Entries never carry a secret: reasons are
//! stable codes or short operator-facing text, never tokens or credentials.
//!
//! This is the write API every action uses. The bypass actions
//! (force/skip/snooze/pin, issues #3-#6) and their reversals record through
//! [`Store::record_decision`] with their action constant and the guards they
//! overrode, exactly like rollback does today.

use super::Store;
use anyhow::Result;
use rusqlite::params;

/// Action names written to the trail. Stable codes; the page translates them.
pub mod action {
    pub const APPLY: &str = "apply";
    pub const APPLY_FAILED: &str = "apply_failed";
    pub const WAIT: &str = "wait";
    pub const HOLD: &str = "hold";
    pub const RELEASE: &str = "release";
    pub const ROLLBACK: &str = "rollback";
    pub const ROLLBACK_FAILED: &str = "rollback_failed";
    pub const RESTART_FAILED: &str = "restart_failed";
    pub const BUMP: &str = "bump";
    pub const RESTART: &str = "restart";
    pub const DEPLOY: &str = "deploy";
    pub const SELF_UPDATE: &str = "self_update";
    pub const SETTINGS_CHANGE: &str = "settings_change";
    pub const FORCE: &str = "force";
    // Bypass actions (issues #3-#6) and their reversals.
    pub const SKIP: &str = "skip";
    pub const UNSKIP: &str = "unskip";
    pub const SNOOZE: &str = "snooze";
    pub const UNSNOOZE: &str = "unsnooze";
    pub const VERIFICATION: &str = "verification";
    /// Planner batch approved for a window, cancelled, or a step dropped (#18).
    pub const PLAN: &str = "plan";
    pub const PIN: &str = "pin";
    pub const UNPIN: &str = "unpin";
}

/// Who decided. `kind` is a stable code the page translates; `name` is the
/// proxy-auth identity when the request carried one.
#[derive(Debug, Clone)]
pub struct Actor {
    pub kind: &'static str,
    pub name: Option<String>,
}

impl Actor {
    /// The owner, through the web page.
    pub fn human(name: Option<String>) -> Self {
        Actor { kind: "human", name }
    }
    /// The auto lane, inside the guards.
    pub fn auto() -> Self {
        Actor { kind: "auto", name: None }
    }
    /// The summarizer: it can only ever hold an update back.
    pub fn brain() -> Self {
        Actor { kind: "brain", name: None }
    }
    /// Dozy itself: policy waits, recovery, missed-webhook catch-up.
    pub fn system() -> Self {
        Actor { kind: "system", name: None }
    }
    /// The owner, on the command line.
    pub fn cli() -> Self {
        Actor { kind: "cli", name: None }
    }
    /// A deploy webhook caller.
    pub fn webhook() -> Self {
        Actor { kind: "webhook", name: None }
    }
}

/// One entry to write. Build with [`NewDecision::new`], then chain.
#[derive(Debug, Clone)]
pub struct NewDecision {
    pub update_id: Option<i64>,
    pub service_key: Option<String>,
    pub action: &'static str,
    pub actor: Actor,
    pub reason: Option<String>,
    pub guards_overridden: Vec<String>,
}

impl NewDecision {
    pub fn new(action: &'static str, actor: Actor) -> Self {
        NewDecision { update_id: None, service_key: None, action, actor, reason: None, guards_overridden: Vec::new() }
    }
    pub fn update(mut self, id: i64, service_key: &str) -> Self {
        self.update_id = Some(id);
        self.service_key = Some(service_key.to_string());
        self
    }
    pub fn service(mut self, service_key: &str) -> Self {
        self.service_key = Some(service_key.to_string());
        self
    }
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
    pub fn guards(mut self, guards: Vec<String>) -> Self {
        self.guards_overridden = guards;
        self
    }
}

/// One row of the trail, as read back.
#[derive(Debug, Clone)]
pub struct Decision {
    pub id: i64,
    pub update_id: Option<i64>,
    pub service_key: Option<String>,
    pub action: String,
    pub actor: String,
    pub actor_name: Option<String>,
    pub reason: Option<String>,
    pub guards_overridden: Vec<String>,
    pub created_at: i64,
}

/// How long the trail is kept. A year of decisions is a few thousand small
/// rows; older entries are pruned on write.
pub const RETENTION_SECONDS: i64 = 365 * 86400;

impl Store {
    /// Writes one audit entry and prunes entries past the retention window.
    /// Best-effort at call sites that already changed Docker: a failed audit
    /// write must not undo a landed update, so callers log and continue.
    pub fn record_decision(&self, entry: &NewDecision) -> Result<i64> {
        let db = self.db();
        let now = crate::now();
        db.execute("DELETE FROM decisions WHERE created_at < ?1", params![now - RETENTION_SECONDS])?;
        db.execute(
            "INSERT INTO decisions (update_id, service_key, action, actor, actor_name, reason, guards_overridden, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                entry.update_id,
                entry.service_key,
                entry.action,
                entry.actor.kind,
                entry.actor.name,
                entry.reason.as_deref().map(|r| r.chars().take(500).collect::<String>()),
                serde_json::to_string(&entry.guards_overridden)?,
                now,
            ],
        )?;
        self.changed();
        Ok(db.last_insert_rowid())
    }

    /// The trail, newest first. Filters combine; `query` matches the service
    /// key or the reason. `limit` is clamped to a sane page size.
    pub fn decisions(
        &self,
        update_id: Option<i64>,
        action: Option<&str>,
        query: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Decision>> {
        let like = query.map(|q| format!("%{}%", q.replace('%', "\\%").replace('_', "\\_")));
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT id, update_id, service_key, action, actor, actor_name, reason, guards_overridden, created_at
             FROM decisions
             WHERE (?1 IS NULL OR update_id = ?1)
               AND (?2 IS NULL OR action = ?2)
               AND (?3 IS NULL OR service_key LIKE ?3 ESCAPE '\\' OR reason LIKE ?3 ESCAPE '\\')
             ORDER BY created_at DESC, id DESC LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![update_id, action, like, limit.clamp(1, 500)], |r| {
            let guards: String = r.get(7)?;
            Ok(Decision {
                id: r.get(0)?,
                update_id: r.get(1)?,
                service_key: r.get(2)?,
                action: r.get(3)?,
                actor: r.get(4)?,
                actor_name: r.get(5)?,
                reason: r.get(6)?,
                guards_overridden: serde_json::from_str(&guards).unwrap_or_default(),
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // One file per test: they run side by side.
    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("dozy-decisions-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Store::open(&path).unwrap(), path)
    }

    #[test]
    fn entries_round_trip_with_actor_reason_and_guards() {
        let (store, path) = store("round-trip");
        store
            .record_decision(
                &NewDecision::new(action::APPLY, Actor::human(Some("samuel".into())))
                    .update(7, "shop/web")
                    .reason("asked by the owner")
                    .guards(vec!["major version".into(), "maturing".into()]),
            )
            .unwrap();
        store
            .record_decision(&NewDecision::new(action::WAIT, Actor::brain()).update(8, "shop/api").reason("breaking changes"))
            .unwrap();
        let all = store.decisions(None, None, None, 50).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].actor, "brain");
        assert_eq!(all[1].actor_name.as_deref(), Some("samuel"));
        assert_eq!(all[1].guards_overridden, ["major version", "maturing"]);
        assert_eq!(store.decisions(Some(7), None, None, 50).unwrap().len(), 1);
        assert_eq!(store.decisions(None, Some(action::WAIT), None, 50).unwrap().len(), 1);
        assert_eq!(store.decisions(None, None, Some("shop/web"), 50).unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn old_entries_are_pruned_on_write() {
        let (store, path) = store("prune");
        store
            .db()
            .execute(
                "INSERT INTO decisions (action, actor, guards_overridden, created_at) VALUES ('apply','auto','[]',?1)",
                params![crate::now() - RETENTION_SECONDS - 1],
            )
            .unwrap();
        store.record_decision(&NewDecision::new(action::APPLY, Actor::auto())).unwrap();
        assert_eq!(store.decisions(None, None, None, 50).unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_file(&path);
    }
}
