//! The global settings and the summarizer, plus what saving them involves.

use super::security::refused;
use super::shell::{Failure, Reply, error, reply};
use crate::config::{self, Backend, Brain};
use crate::i18n::s;
use crate::{App, brain};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) type Fields = Json<HashMap<String, String>>;

pub(super) fn field<'a>(form: &'a HashMap<String, String>, name: &str) -> &'a str {
    form.get(name).map_or("", |v| v.trim())
}

/// Settings are read at start: finish what is in progress, exit, and let systemd start again.
pub(super) fn saved(app: &Arc<App>, note: &str) -> Response {
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        app.reload.notify_one();
    });
    Json(json!({ "note": note })).into_response()
}

fn invalid(message: &str) -> Response {
    error(StatusCode::UNPROCESSABLE_ENTITY, message)
}

pub(super) fn table(pairs: Vec<(&str, toml::Value)>) -> toml::Table {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub(super) async fn settings(State(app): State<Arc<App>>) -> Reply {
    let brain = &app.brain;
    let backend = match brain.backend {
        Backend::None => "none",
        Backend::Openai => "openai",
        Backend::Opencode => "opencode",
    };
    let data = json!({
        "updates": {
            "update_at": app.config.update_at.as_deref().unwrap_or(""),
            "default_lane": match app.config.default_lane {
                crate::policy::Lane::Auto => "auto",
                crate::policy::Lane::Ask => "ask",
                crate::policy::Lane::Never => "never",
            },
            "min_age": app.config.min_age,
            "auto_rollback": if app.config.auto_rollback { "yes" } else { "no" },
            "digest_at": app.config.digest_at,
            "language": app.config.language,
        },
        "brain": { "backend": backend, "base_url": brain.base_url.as_deref().unwrap_or(""), "model": brain.model },
        "checkpoints": app.config.checkpoints.join(", "),
        "ntfy_topic": app.config.ntfy.as_ref().map(|n| &n.topic),
        "backup_max_age": app.config.backup_max_age,
        "checked_at": app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok()),
    });
    reply(&app, data)
}

pub(super) async fn save_updates(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let mut change = table(vec![
        ("update_at", toml::Value::from(field(&form, "update_at"))),
        ("digest_at", toml::Value::from(field(&form, "digest_at"))),
        ("default_lane", toml::Value::from(field(&form, "default_lane"))),
        ("min_age", toml::Value::from(field(&form, "min_age"))),
        ("auto_rollback", toml::Value::from(field(&form, "auto_rollback") == "yes")),
    ]);
    // A page that does not send it (a tab left open across an upgrade) keeps the current one.
    let language = field(&form, "language");
    if !language.is_empty() {
        change.insert("language".into(), config::normalize_language(language).into());
    }
    match config::save_overrides(&app.config_path, change) {
        Ok(()) => saved(&app, ""),
        Err(e) => invalid(&format!("{e:#}")),
    }
}

fn write_private(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(content.as_bytes())
}

pub(super) async fn save_brain(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let mut next: Brain = app.brain.clone();
    next.backend = match field(&form, "backend") {
        "openai" => Backend::Openai,
        "opencode" => Backend::Opencode,
        _ => Backend::None,
    };
    next.model = field(&form, "model").to_string();
    let base_url = Some(field(&form, "base_url").trim_end_matches('/').to_string()).filter(|u| !u.is_empty());
    if let Some(url) = &base_url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Ok(invalid(s().api_address_scheme));
    }
    let moved = base_url != next.base_url;
    next.base_url = base_url;
    let mut note = "";
    let key = field(&form, "key");
    if !key.is_empty() {
        let path = app.config.data_dir.join("llm.key");
        write_private(&path, key)?;
        next.api_key_file = Some(path);
        next.api_key_env = None;
    } else if moved && (next.api_key_file.is_some() || next.api_key_env.is_some()) {
        // Whoever can reach this page must not be able to send the stored key somewhere else.
        next.api_key_file = None;
        next.api_key_env = None;
        note = s().api_address_changed;
    }
    Ok(match next.save(&app.config_path.with_file_name("brain.toml")) {
        Ok(()) => saved(&app, note),
        Err(e) => invalid(&format!("{e:#}")),
    })
}

pub(super) async fn test_brain(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let request = brain::Request { service: "exemple", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
    let _one = app.summarizing.lock().await;
    let started = std::time::Instant::now();
    let outcome = brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, &app.config.language, &request).await;
    Json(match outcome {
        Ok(a) => json!({
            "seconds": started.elapsed().as_secs_f64(),
            "risk": a.risk.to_string(),
            "summary": a.summary,
            "breaking": a.breaking,
        }),
        Err(e) => json!({ "failure": format!("{e:#}") }),
    })
    .into_response()
}
