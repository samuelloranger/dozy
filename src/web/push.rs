//! Web Push subscriptions from the settings page: list status, subscribe, unsubscribe and test.

use super::security::refused;
use super::shell::{Reply, error, reply};
use crate::store::PushSubscription;
use crate::{App, now};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;

fn status_data(app: &App) -> anyhow::Result<Value> {
    Ok(json!({
        "key": app.vapid.public,
        "subscriptions": app.store.push_subscription_count()?,
    }))
}

fn status_response(app: &App) -> Response {
    match status_data(app) {
        Ok(data) => match reply(app, data) {
            Ok(response) => response,
            Err(failure) => failure.into_response(),
        },
        Err(e) => {
            eprintln!("push status: {e:#}");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Notifications indisponibles.")
        }
    }
}

pub(super) async fn status(State(app): State<Arc<App>>) -> Reply {
    let data = status_data(&app)?;
    reply(&app, data)
}

fn invalid(message: &str) -> Response {
    error(StatusCode::UNPROCESSABLE_ENTITY, message)
}

/// The push service endpoint plus its two base64url keys. Kept narrow because these strings
/// later go to the Web Push encryption and HTTP client.
fn valid_endpoint(value: &str) -> bool {
    value.starts_with("https://")
        && value.len() <= 2048
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn valid_key(value: &str) -> bool {
    (10..=512).contains(&value.len())
        && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='))
}

fn string_field<'a>(body: &'a Value, name: &str) -> &'a str {
    body.get(name).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

pub(super) async fn subscribe(State(app): State<Arc<App>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let endpoint = string_field(&body, "endpoint");
    let keys = body.get("keys");
    let p256dh = keys.map(|k| string_field(k, "p256dh")).unwrap_or("");
    let auth = keys.map(|k| string_field(k, "auth")).unwrap_or("");
    if !valid_endpoint(endpoint) || !valid_key(p256dh) || !valid_key(auth) {
        return invalid("Abonnement aux notifications invalide.");
    }
    let subscription = PushSubscription { endpoint: endpoint.to_string(), p256dh: p256dh.to_string(), auth: auth.to_string() };
    if let Err(e) = app.store.save_push_subscription(&subscription, now()) {
        eprintln!("push subscribe: {e:#}");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "Impossible d’enregistrer cet appareil.");
    }
    status_response(&app)
}

pub(super) async fn unsubscribe(State(app): State<Arc<App>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let endpoint = string_field(&body, "endpoint");
    if endpoint.is_empty() || endpoint.len() > 2048 {
        return invalid("Abonnement aux notifications invalide.");
    }
    if let Err(e) = app.store.delete_push_subscription(endpoint) {
        eprintln!("push unsubscribe: {e:#}");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "Impossible de retirer cet appareil.");
    }
    status_response(&app)
}

pub(super) async fn test(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    match crate::push::send_test(&app).await {
        Ok(report) => match reply(&app, json!(report)) {
            Ok(response) => response,
            Err(failure) => failure.into_response(),
        },
        Err(e) => {
            eprintln!("push test: {e:#}");
            error(StatusCode::INTERNAL_SERVER_ERROR, "L’envoi de la notification a échoué.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_fields_are_checked_before_storage() {
        assert!(valid_endpoint("https://web.push.apple.com/abc"));
        assert!(!valid_endpoint("http://web.push.apple.com/abc"));
        assert!(!valid_endpoint("https://web.push.apple.com/a b"));
        assert!(valid_key("BGa4N1PI79lboMR_YrwCiCsgp35DRvedt7opHcf0yM3iOBTSoQYqQLwWxAfRKE6tsDnReWmhsImkhDF_DBdkNSU"));
        assert!(valid_key("EvcWjEgzr4rbvhfi3yds0A"));
        assert!(!valid_key("short"));
        assert!(!valid_key("bad key with spaces"));
    }
}
