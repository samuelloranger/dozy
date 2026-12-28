//! Signature view: each update and its watch window on one shared time axis. The app draws it.

use crate::notify::name;
use crate::store::Update;
use serde_json::{Value, json};

/// The axis starts this long before now.
const PAST: i64 = 26 * 3600;

pub(super) fn night(updates: &[Update], checkpoints: &[i64], at: i64) -> Value {
    let window = *checkpoints.last().unwrap_or(&86400);
    let mut rows: Vec<&Update> = updates
        .iter()
        .filter(|u| u.happened() && u.applied() && u.status != "superseded" && u.applied_at + window > at - PAST)
        .collect();
    rows.sort_by_key(|u| u.applied_at);
    let skip = rows.len().saturating_sub(12);
    json!({
        "now": at,
        "checkpoints": checkpoints,
        "rows": rows.iter().skip(skip).map(|u| json!({
            "id": u.id,
            "name": name(&u.key),
            "status": u.status,
            "applied_at": u.applied_at,
            "decided_at": u.decided_at,
        })).collect::<Vec<_>>(),
    })
}
