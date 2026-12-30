//! One service: its journal, its restart button and its own settings.

use super::queries::source_of;
use super::security::{actor, refused};
use super::settings::{Fields, field, save_config_change, saved, table};
use super::shell::{Reply, error, reply};
use crate::i18n::s;
use crate::notify::{name, reason};
use crate::policy::Lane;
use crate::{App, docker, notes, update};
use axum::Json;
use serde::Deserialize;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn service(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>) -> Reply {
    update::expire_deferrals(&app)?;
    let key = format!("{project}/{service}");
    let Some(known) = app.store.known()?.into_iter().find(|k| k.key == key) else {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_service));
    };
    let running = docker::containers(&app.config().stacks_dir).await?.into_iter().find(|c| c.key() == key);
    let logs = match &running {
        Some(c) => docker::logs(&c.id, 200).await.unwrap_or_else(|e| format!("{e:#}")),
        None => String::new(),
    };
    let config = app.config();
    let settings = config.services.get(&key);
    let lane = running.as_ref().map(|c| update::lane(&app, c)).unwrap_or(config.default_lane);
    let pending = app.store.pending_for(&key)?;
    let newer = app.store.new_tags(false)?.into_iter().find(|t| t.key == key);
    let pin = update::pinned(&app, &key)?;
    let data = json!({
        "name": name(&key),
        "state": known.state,
        "image_ref": known.image_ref,
        "checking": super::check::checking(&app, Some(&key)) || app.running.try_lock().is_err(),
        "pending": pending.map(|u| json!({
            "id": u.id,
            "reason": reason(u.reason.as_deref().unwrap_or("approval required")),
            "error": u.last_error.as_deref().map(reason),
        })),
        "newer": newer.map(|t| json!({
            "current": t.current,
            "latest": t.latest,
            "major": crate::policy::major_bump(Some(&t.current), Some(&t.latest)),
        })),
        "settings": {
            "lane": lane_code(lane),
            "probe": settings.and_then(|s| s.probe.as_deref()).unwrap_or(""),
            "notes": source_of(&app, &known).unwrap_or_default(),
            "min_age": settings.and_then(|s| s.min_age.as_deref()).unwrap_or(""),
            "ignore": if settings.is_some_and(|s| s.ignore) { "yes" } else { "no" },
            "backup": settings.and_then(|s| s.backup.as_deref()).unwrap_or(""),
            "auto_rollback": if settings.is_some_and(|s| s.auto_rollback) { "yes" } else { "no" },
        },
        "pin": pin.map(|p| json!({
            "until": p.until,
            "reason": p.reason,
            "expiring_soon": p.until <= crate::now() + update::PIN_REMIND_WITHIN,
        })),
        "pin_max_days": update::PIN_MAX_DAYS,
        "logs": logs,
    });
    reply(&app, data)
}

pub(super) async fn restart(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, headers: HeaderMap) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    update::restart(&app, &format!("{project}/{service}"), actor(&app, &headers)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize, Default)]
pub(super) struct Bump {
    #[serde(default)]
    tag: Option<String>,
}

/// Changes the image tag written in the compose file to the proposed (or requested) one.
pub(super) async fn bump(
    State(app): State<Arc<App>>,
    Path((project, service)): Path<(String, String)>,
    headers: HeaderMap,
    Json(form): Json<Bump>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    if !app.store.known()?.iter().any(|k| k.key == key) {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_service));
    }
    match update::bump(&app, &project, &service, form.tag.as_deref(), actor(&app, &headers)).await {
        Ok(id) => reply(&app, json!({ "id": id })),
        Err(e) => Ok(error(StatusCode::UNPROCESSABLE_ENTITY, &format!("{e:#}"))),
    }
}

pub(super) async fn save_service(
    State(app): State<Arc<App>>,
    Path((project, service)): Path<(String, String)>,
    headers: HeaderMap,
    Json(form): Fields,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    if !app.store.known()?.iter().any(|k| k.key == key) {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_service));
    }
    let notes_value = field(&form, "notes");
    let notes_setting = if notes_value.is_empty() {
        String::new()
    } else {
        match notes::repo_slug(&format!("github:{}", notes_value.trim_start_matches("github:"))) {
            Some(slug) => format!("github:{slug}"),
            None => return Ok(error(StatusCode::UNPROCESSABLE_ENTITY, s().api_notes_source)),
        }
    };
    let mut values = vec![
        ("lane", toml::Value::from(field(&form, "lane"))),
        ("probe", toml::Value::from(field(&form, "probe"))),
        ("notes", toml::Value::from(notes_setting)),
        ("ignore", toml::Value::from(field(&form, "ignore") == "yes")),
        ("backup", toml::Value::from(field(&form, "backup"))),
    ];
    // Absent leaves it alone; empty goes back to the default.
    if form.contains_key("min_age") {
        values.push(("min_age", toml::Value::from(field(&form, "min_age"))));
    }
    if form.contains_key("auto_rollback") {
        values.push(("auto_rollback", toml::Value::from(field(&form, "auto_rollback") == "yes")));
    }
    let services = table(vec![(key.as_str(), toml::Value::Table(table(values)))]);
    let change = table(vec![("services", toml::Value::Table(services))]);
    let _saving = app.saving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Ok(match save_config_change(&app, change, actor(&app, &headers)) {
        Ok(()) => saved(&app, ""),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &e),
    })
}

pub(super) fn lane_code(lane: Lane) -> &'static str {
    match lane {
        Lane::Auto => "auto",
        Lane::Ask => "ask",
        Lane::Never => "never",
    }
}

#[derive(Deserialize, Default)]
pub(super) struct PinBody {
    /// Expiry as epoch seconds. Mandatory, future, at most 90 days out;
    /// all three are enforced server-side in `update::pin`.
    #[serde(default)]
    until: Option<i64>,
    #[serde(default)]
    reason: Option<String>,
}

/// POST /api/service/{project}/{service}/pin {until, reason?} (#6).
/// The pin sits next to the lane on the page and never changes it.
pub(super) async fn pin(
    State(app): State<Arc<App>>,
    Path((project, service)): Path<(String, String)>,
    headers: HeaderMap,
    body: Option<Json<PinBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    if !app.store.known()?.iter().any(|k| k.key == key) {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_service));
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    Ok(match update::pin(&app, &key, body.until.unwrap_or(0), actor(&app, &headers), body.reason) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &format!("{e:#}")),
    })
}

/// POST /api/service/{project}/{service}/unpin {reason?} (#6).
pub(super) async fn unpin(
    State(app): State<Arc<App>>,
    Path((project, service)): Path<(String, String)>,
    headers: HeaderMap,
    body: Option<Json<PinBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    if !app.store.known()?.iter().any(|k| k.key == key) {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_service));
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    Ok(match update::unpin(&app, &key, actor(&app, &headers), body.reason) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &format!("{e:#}")),
    })
}
