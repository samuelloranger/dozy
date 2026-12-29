//! The updates and deployments of a week. The app searches and sorts them into tabs.

use super::shell::{Reply, deploy, reply, row};
use crate::{App, now};
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn history(State(app): State<Arc<App>>) -> Reply {
    crate::update::expire_deferrals(&app)?;
    let since = now() - 7 * 86400;
    let mut updates = app.store.since(since)?;
    // A skip is permanent until undone and a snooze is dated: both stay in
    // history past the week, so they can be reversed from there (#4, #5).
    for old in app.store.deferred()? {
        if !updates.iter().any(|u| u.id == old.id) {
            updates.push(old);
        }
    }
    let deploys = app.store.deploys(since)?;
    let data = json!({
        "updates": updates.iter().map(row).collect::<Vec<_>>(),
        "deploys": deploys.iter().map(deploy).collect::<Vec<_>>(),
    });
    reply(&app, data)
}

/// One audit entry as the page reads it. Reason and actor are stable codes;
/// the page translates the ones it knows and shows the rest as written.
pub(super) fn decision(d: &crate::store::Decision) -> serde_json::Value {
    json!({
        "id": d.id,
        "update_id": d.update_id,
        "service": d.service_key,
        "name": d.service_key.as_deref().map(crate::notify::name),
        "action": d.action,
        "actor": d.actor,
        "actor_name": d.actor_name,
        "reason": d.reason,
        "guards": d.guards_overridden,
        "at": d.created_at,
    })
}

#[derive(Deserialize, Default)]
pub(super) struct DecisionsQuery {
    action: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
}

/// The decisions audit trail, newest first, filterable by action and text.
pub(super) async fn decisions(State(app): State<Arc<App>>, Query(query): Query<DecisionsQuery>) -> Reply {
    let entries = app.store.decisions(
        None,
        query.action.as_deref().filter(|a| !a.is_empty()),
        query.q.as_deref().map(str::trim).filter(|q| !q.is_empty()),
        query.limit.unwrap_or(100),
    )?;
    reply(&app, json!({ "decisions": entries.iter().map(decision).collect::<Vec<_>>() }))
}
