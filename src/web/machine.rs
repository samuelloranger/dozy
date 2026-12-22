//! What other programs call: the health probe and the deploy webhooks. No login.

use super::security::hex;
use crate::{App, now, update};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) async fn webhook(State(app): State<Arc<App>>, Path(token): Path<String>) -> Response {
    let digest = hex(&Sha256::digest(token.as_bytes()));
    let Some(hook) = app.config.webhooks.iter().find(|w| w.token_sha256.eq_ignore_ascii_case(&digest)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let name = hook.name.clone();
    tokio::spawn(async move {
        let outcome = update::deploy(&app, &name).await;
        eprintln!("deploy {name}: {outcome:?}");
        if let Err(e) = crate::notify::deployed(&app, &name, &outcome).await {
            eprintln!("notification failed: {e:#}");
        }
    });
    (StatusCode::ACCEPTED, "accepted").into_response()
}

/// Not healthy when the observer has stopped looking: what an outside monitor should ask.
pub(super) async fn health(State(app): State<Arc<App>>) -> Response {
    let interval = crate::config::duration(&app.config.interval).map_or(30, |d| d.as_secs() as i64);
    // A long recreation holds the observer back: leave room for it.
    let limit = (interval * 10).max(900);
    match app.store.meta("last_event_at").ok().flatten().and_then(|v| v.parse::<i64>().ok()) {
        Some(at) if now() - at > limit => {
            (StatusCode::SERVICE_UNAVAILABLE, format!("no cycle for {} s", now() - at)).into_response()
        }
        _ => "ok".into_response(),
    }
}
