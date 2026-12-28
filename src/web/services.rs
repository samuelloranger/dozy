//! Every service Dozy sees, and what it lacks to judge it.

use super::queries::{is_blind, source_of};
use super::shell::{Reply, reply};
use crate::App;
use crate::notify::name;
use axum::extract::State;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn services(State(app): State<Arc<App>>) -> Reply {
    let newer = app.store.new_tags(false)?;
    let mut services = Vec::new();
    for s in app.store.known()? {
        let verified = app.store.source(&s.key)?;
        let proof = if app.config.services.get(&s.key).is_some_and(|c| c.probe.is_some()) {
            Some("probe")
        } else {
            (!s.health.is_empty()).then_some("healthcheck")
        };
        services.push(json!({
            "key": s.key,
            "name": name(&s.key),
            "image_ref": s.image_ref,
            "state": s.state,
            "newer": newer.iter().find(|t| t.key == s.key).map(|t| &t.latest),
            "proof": proof,
            "blind": is_blind(&app, &s),
            "repo": source_of(&app, &s),
            "source_kind": verified.as_ref().map(|v| &v.kind),
            "checked_at": verified.as_ref().map(|v| v.checked_at),
        }));
    }
    reply(&app, json!({ "services": services }))
}
