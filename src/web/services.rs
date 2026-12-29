//! Every service Dozy sees, and what it lacks to judge it.

use super::queries::{is_blind, source_of};
use super::service::lane_code;
use super::shell::{Reply, reply};
use crate::notify::name;
use crate::{App, docker, now, update};
use axum::extract::State;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn services(State(app): State<Arc<App>>) -> Reply {
    update::expire_deferrals(&app)?;
    let newer = app.store.new_tags(false)?;
    let pins = app.store.pins(now())?;
    // The lane filter needs the effective lane, including the opt-out label
    // only a running container carries. Docker being unreachable must not
    // break the list: fall back to the configured lane, like the detail page
    // does for a service that is not running.
    let running = docker::containers(&app.config().stacks_dir).await.unwrap_or_default();
    let mut services = Vec::new();
    for s in app.store.known()? {
        let verified = app.store.source(&s.key)?;
        let proof = if app.config().services.get(&s.key).is_some_and(|c| c.probe.is_some()) {
            Some("probe")
        } else {
            (!s.health.is_empty()).then_some("healthcheck")
        };
        services.push(json!({
            "key": s.key,
            "name": name(&s.key),
            "image_ref": s.image_ref,
            "state": s.state,
            "lane": lane_code(
                running
                    .iter()
                    .find(|c| c.key() == s.key)
                    .map(|c| update::lane(&app, c))
                    .unwrap_or_else(|| {
                        app.config()
                            .services
                            .get(&s.key)
                            .and_then(|c| c.lane)
                            .unwrap_or(app.config().default_lane)
                    }),
            ),
            "newer": newer.iter().find(|t| t.key == s.key).map(|t| &t.latest),
            "pin_until": pins.iter().find(|p| p.key == s.key).map(|p| p.until),
            "pin_expiring_soon": pins.iter().find(|p| p.key == s.key)
                .is_some_and(|p| p.until <= now() + update::PIN_REMIND_WITHIN),
            "proof": proof,
            "blind": is_blind(&app, &s),
            "repo": source_of(&app, &s),
            "source_kind": verified.as_ref().map(|v| &v.kind),
            "checked_at": verified.as_ref().map(|v| v.checked_at),
        }));
    }
    reply(&app, json!({ "services": services }))
}
