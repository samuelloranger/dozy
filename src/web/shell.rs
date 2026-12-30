//! What every answer of the API shares: the frame's data, errors and the rows shown in tables.

use super::queries::needs;
use super::security::csrf;
use crate::App;
use crate::i18n::s;
use crate::notify::{name, version};
use crate::store::{Deploy, Update};
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

pub(super) struct Failure(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Failure(e.into())
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        eprintln!("page: {:#}", self.0);
        error(StatusCode::INTERNAL_SERVER_ERROR, s().api_page_unavailable)
    }
}
pub(super) type Reply = Result<Response, Failure>;

pub(super) fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// A page's data, with what the frame around it shows and the token its forms send back.
pub(super) fn reply(app: &App, mut data: Value) -> Reply {
    data["shell"] = json!({
        "needs": needs(app)?,
        "checked_at": app.store.meta("last_event_at")?.and_then(|v| v.parse::<i64>().ok()),
        "update_at": app.config().update_at,
        "csrf": csrf(),
        "language": app.config().language,
        "self_update": {
            "current": crate::version::CURRENT,
            "available": crate::self_update::served_available(app.store.meta("self_update_available")?),
        },
    });
    Ok(Json(data).into_response())
}

/// The compact risk badge data tables and the home page show.
pub(super) fn risk_badge(u: &Update) -> Value {
    u.shown_risk().map_or(Value::Null, |assessment| {
        json!({
            "level": assessment.level,
            "score": assessment.score,
            "reason": assessment.reasons.first(),
        })
    })
}

/// The verification verdict as tables and cards read it (#19). Codes stay
/// codes; the page translates them.
pub(super) fn verification(u: &Update) -> Value {
    json!({
        "verdict": u.verify_verdict,
        "reason": u.verify_reason,
        "evidence": u.verify_evidence,
        "at": u.verify_at,
        "log_errors": u.verify_log_errors,
        "window_seconds": u.verify_window_seconds,
        "recommend_rollback": u.rollback_recommended(),
    })
}

pub(super) fn row(u: &Update) -> Value {
    json!({
        "id": u.id,
        "key": u.key,
        "name": name(&u.key),
        "version": version(u),
        "state": u.status,
        "status": if u.scheduled() { "scheduled" } else { &u.status },
        "applied_at": u.applied_at,
        "defer_until": u.defer_until,
        "risk": risk_badge(u),
        "verification": verification(u),
    })
}

pub(super) fn deploy(d: &Deploy) -> Value {
    json!({ "name": d.name, "at": d.at, "outcome": d.outcome, "detail": d.detail })
}
