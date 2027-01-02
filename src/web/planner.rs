//! The smart planner on Home (#18): the proposed batch, its exclusions,
//! the suggested window, and the three things the owner can do with it —
//! apply it now, approve it for the window, cancel a scheduled batch.
//! Every approval is revalidated against a fresh plan server-side.

use super::security::{actor, refused};
use super::shell::{Reply, error, reply, risk_badge};
use crate::notify::{name, version};
use crate::update::planner;
use crate::{App, update};
use axum::extract::{Json, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use std::sync::Arc;

async fn plan_json(app: &App) -> anyhow::Result<Value> {
    let proposal = planner::propose(app).await?;
    let running = if proposal.last_outcome.is_some() {
        update::containers(app).await.unwrap_or_default()
    } else {
        Default::default()
    };
    let step = |s: &crate::planner::Step| {
        let update_row = app.store.update(s.id).ok().flatten();
        json!({
            "id": s.id,
            "key": s.key,
            "name": name(&s.key),
            "version": update_row.as_ref().map(version),
            "risk": update_row.as_ref().map(risk_badge),
            "after": s.after.iter().map(|key| name(key)).collect::<Vec<_>>(),
            "restarts": s.restarts.iter().map(|key| name(key)).collect::<Vec<_>>(),
            "backup": s.backup,
            "rollback_to": s.rollback_to,
            "to_version": s.to_version,
        })
    };
    let outcome = match &proposal.last_outcome {
        Some(outcome) => {
            let mut rollback = Vec::new();
            for id in outcome.applied.iter().chain(outcome.failed.iter()) {
                if let Some(u) = app.store.update(*id)?
                    && update::can_roll_back(&u, &running).await
                {
                    rollback.push(json!({
                        "id": u.id,
                        "name": name(&u.key),
                        "current_version": u.to_version,
                        "restore_version": u.from_version,
                    }));
                }
            }
            json!({
                "at": outcome.at,
                "applied": outcome.applied,
                "failed": outcome.failed,
                "error": outcome.error,
                "remaining": outcome.remaining,
                "dropped": outcome.dropped,
                "expired": outcome.expired,
                "rollback": rollback,
            })
        }
        None => Value::Null,
    };
    Ok(json!({
        "enabled": app.config().planner_enabled,
        "batch": proposal.plan.batch.iter().map(step).collect::<Vec<_>>(),
        "excluded": proposal.plan.excluded.iter().map(|e| json!({
            "id": e.id,
            "key": e.key,
            "name": name(&e.key),
            "reasons": e.reasons,
        })).collect::<Vec<_>>(),
        "window": {
            "at": proposal.window.at,
            "source": proposal.window.source,
            "applies": proposal.window.applies,
            "snoozes": proposal.window.snoozes,
        },
        "scheduled": proposal.scheduled.as_ref().map(|s| json!({ "ids": s.ids, "at": s.at })),
        "running": proposal.running,
        "last_outcome": outcome,
    }))
}

pub(super) async fn plan(State(app): State<Arc<App>>) -> Reply {
    update::expire_deferrals(&app)?;
    reply(&app, plan_json(&app).await?)
}

#[derive(serde::Deserialize, Default)]
pub(super) struct ApproveBody {
    #[serde(default)]
    ids: Vec<i64>,
    /// Local `HH:MM` maintenance window, for the schedule action.
    #[serde(default)]
    window: Option<String>,
}

fn refused_plan(e: &anyhow::Error) -> axum::response::Response {
    let status = if matches!(e.to_string().as_str(), "plan changed" | "batch already running") {
        StatusCode::CONFLICT
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    error(status, &format!("{e:#}"))
}

/// POST /api/plan/apply {ids} — approve and start now, stopping at the
/// first failure. Refusals (a stale plan, a batch already running) answer
/// here; the batch runs in the background and the page polls /api/plan for
/// the running steps and then the outcome, so a proxy timeout or a refresh
/// cannot cancel it halfway.
pub(super) async fn apply(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Option<Json<ApproveBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let ids = body.map(|Json(b)| b.ids).unwrap_or_default();
    match planner::start_batch(app.clone(), &ids, actor(&app, &headers)).await {
        Ok(()) => Ok(StatusCode::ACCEPTED.into_response()),
        Err(e) => Ok(refused_plan(&e)),
    }
}

/// POST /api/plan/schedule {ids, window} — approve for the maintenance
/// window (the next occurrence of that local time).
pub(super) async fn schedule(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Option<Json<ApproveBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let at = match body.window.as_deref().map(planner::next_window).transpose() {
        Ok(Some(at)) => at,
        Ok(None) => return Ok(error(StatusCode::UNPROCESSABLE_ENTITY, "window required")),
        Err(e) => return Ok(refused_plan(&e)),
    };
    match planner::schedule(&app, &body.ids, at, actor(&app, &headers)).await {
        Ok(_) => reply(&app, plan_json(&app).await?),
        Err(e) => Ok(refused_plan(&e)),
    }
}

/// POST /api/plan/cancel — drop the scheduled batch.
pub(super) async fn cancel(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    planner::cancel(&app, actor(&app, &headers)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// POST /api/plan/dismiss — the owner has seen the last outcome and dealt
/// with its rollback offers: clear it from the card.
pub(super) async fn dismiss(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    planner::dismiss_outcome(&app)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
