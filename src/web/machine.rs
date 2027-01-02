//! What other programs call: the health probe and the deploy webhooks. No login.

use super::security::hex;
use crate::{App, now, update};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const WEBHOOK_LIMIT: usize = 10;
const WEBHOOK_WINDOW: Duration = Duration::from_secs(60);

static WEBHOOK_ATTEMPTS: OnceLock<Mutex<HashMap<IpAddr, VecDeque<Instant>>>> = OnceLock::new();

fn limited(peer: IpAddr) -> bool {
    let now = Instant::now();
    let mut clients = WEBHOOK_ATTEMPTS.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    clients.retain(|_, attempts| {
        while attempts.front().is_some_and(|at| now.duration_since(*at) >= WEBHOOK_WINDOW) {
            attempts.pop_front();
        }
        !attempts.is_empty()
    });
    let attempts = clients.entry(peer).or_default();
    if attempts.len() >= WEBHOOK_LIMIT {
        true
    } else {
        attempts.push_back(now);
        false
    }
}

pub(super) async fn webhook(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    if limited(peer.ip()) {
        let mut response = StatusCode::TOO_MANY_REQUESTS.into_response();
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let config = app.config();
    let Some(hook) = config.webhooks.iter().find(|w| w.name == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(token) = headers.get("x-dozy-token").and_then(|value| value.to_str().ok()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let digest = hex(&Sha256::digest(token.as_bytes()));
    if !hook.token_sha256.eq_ignore_ascii_case(&digest) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let name = hook.name.clone();
    tokio::spawn(async move {
        let outcome = update::deploy(&app, &name, crate::store::Actor::webhook()).await;
        eprintln!("deploy {name}: {outcome:?}");
        if let Err(e) = crate::notify::deployed(&app, &name, &outcome).await {
            eprintln!("notification failed: {e:#}");
        }
    });
    (StatusCode::ACCEPTED, "accepted").into_response()
}

/// Not healthy when the observer has stopped looking: what an outside monitor should ask.
pub(super) async fn health(State(app): State<Arc<App>>) -> Response {
    let interval = crate::config::duration(&app.config().interval).map_or(30, |d| d.as_secs() as i64);
    // A long recreation holds the observer back: leave room for it.
    let limit = interval.saturating_mul(10).max(900);
    match app.store.meta("last_event_at").ok().flatten().and_then(|v| v.parse::<i64>().ok()) {
        Some(at) if now() - at > limit => {
            (StatusCode::SERVICE_UNAVAILABLE, format!("no cycle for {} s", now() - at)).into_response()
        }
        _ => "ok".into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_attempts_are_limited_per_peer() {
        let peer = IpAddr::from([192, 0, 2, 42]);
        for _ in 0..WEBHOOK_LIMIT {
            assert!(!limited(peer));
        }
        assert!(limited(peer));
    }
}
