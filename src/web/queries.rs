//! What the pages ask of the store and the configuration.

use crate::store::{Known, Update};
use crate::{App, notes, now};
use std::collections::HashMap;

/// The last three days, plus whatever still waits for a decision.
pub(super) fn current_updates(app: &App, at: i64) -> anyhow::Result<Vec<Update>> {
    let mut updates = app.store.since(at - 3 * 86400)?;
    for old in app.store.waiting()? {
        if !updates.iter().any(|u| u.id == old.id) {
            updates.push(old);
        }
    }
    Ok(updates)
}

/// The count shown next to the home link.
pub(super) fn needs(app: &App) -> anyhow::Result<usize> {
    let at = now();
    Ok(needs_attention(&current_updates(app, at)?, at).len())
}

pub(super) fn needs_attention(updates: &[Update], at: i64) -> Vec<&Update> {
    // A failure stays in front until a newer update of the same service replaces it, at most 3 days.
    let mut latest: HashMap<&str, &Update> = HashMap::new();
    for u in updates {
        let entry = latest.entry(&u.key).or_insert(u);
        if u.id > entry.id {
            *entry = u;
        }
    }
    let mut failed: Vec<&Update> = latest
        .into_values()
        .filter(|u| {
            (u.status == "pending" && !u.scheduled())
                || (matches!(u.status.as_str(), "failed" | "rolled_back")
                    && at - u.decided_at.unwrap_or(u.applied_at) < 3 * 86400)
                // A degraded/failed verification recommends a rollback on
                // Home until it happens or a newer update replaces it (#8/#19).
                || (u.rollback_recommended()
                    && at - u.verify_at.unwrap_or(u.applied_at) < 3 * 86400)
        })
        .collect();
    failed.sort_by_key(|u| -u.id);
    failed
}

pub(super) fn source_of(app: &App, service: &Known) -> Option<String> {
    let configured = app.config().services.get(&service.key).and_then(|s| s.notes.clone());
    if let Some(configured) = configured {
        return notes::repo_slug(&configured);
    }
    match app.store.source(&service.key).ok().flatten() {
        Some(verified) => verified.repo,
        // Not looked at yet: the image's label is all there is.
        None => service.source.as_deref().and_then(notes::repo_slug),
    }
}

/// Notes are missing and could be had.
pub(super) fn lacks_notes(app: &App, service: &Known) -> bool {
    source_of(app, service).is_none() && !app.store.source(&service.key).ok().flatten().is_some_and(|s| s.not_expected())
}

pub(super) fn has_proof(app: &App, service: &Known) -> bool {
    !service.health.is_empty() || app.config().services.get(&service.key).is_some_and(|s| s.probe.is_some())
}

/// Dozy cannot judge this one well: no proof of health, or no release notes.
pub(super) fn is_blind(app: &App, service: &Known) -> bool {
    !has_proof(app, service) || lacks_notes(app, service)
}
