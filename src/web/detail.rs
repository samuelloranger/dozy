//! One update: what changes, the checkpoints, the proof, and the actions that fit its state.

use super::security::{actor, refused};
use super::shell::{Reply, error, reply, verification};
use crate::config::Backend;
use crate::i18n::s;
use crate::docker;
use crate::notify::{name, reason, version};
use crate::store::{NewDecision, Update, action};
use crate::{App, update};
use axum::extract::{Json, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) async fn detail(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Reply {
    // An expired snooze reappears on its own, even if this page wakes first.
    update::expire_deferrals(&app)?;
    let Some(u) = app.store.update(id)? else {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_update));
    };
    let config = app.config();
    let offsets = config.checkpoint_seconds()?;
    let previous = update::can_roll_back(&u, &update::containers(&app).await.unwrap_or_default()).await;
    let done = app.store.checkpoints(u.id)?;
    let busy = app.backing_up.lock().unwrap_or_else(|p| p.into_inner()).contains(&u.id);
    let short = |image: &str| image.trim_start_matches("sha256:").chars().take(12).collect::<String>();
    let checkpoints = (u.status != "done" && u.applied()).then(|| {
        offsets
            .iter()
            .enumerate()
            .map(|(position, offset)| {
                let found = done.iter().find(|c| c.position == position as i64);
                json!({
                    "label": config.checkpoints[position],
                    "at": found.map_or(u.applied_at + offset, |c| c.at),
                    "result": found.map(|c| &c.result),
                    "restarts": found.and_then(|c| c.restarts),
                    "health": found.and_then(|c| c.health.as_deref()),
                })
            })
            .collect::<Vec<Value>>()
    });
    let shown = u.shown_risk();
    let excluded = matches!(u.status.as_str(), "pending" | "held") && excluded(&app, &u).await;
    let pinned = update::pinned(&app, &u.key)?.is_some();
    let data = json!({
        "id": u.id,
        "name": name(&u.key),
        "version": version(&u),
        "state": u.status,
        "status": if u.scheduled() { "scheduled" } else { &u.status },
        "busy": busy,
        "defer_until": u.defer_until,
        "snooze_days": update::SNOOZE_DAYS,
        "actions": if busy { Vec::new() } else { actions(&app, &u, previous, excluded || pinned) },
        "reason": u.reason.as_deref().map(reason),
        "last_error": u.last_error.as_deref().filter(|_| !busy).map(reason),
        "summary": u.summary,
        "risk": u.risk,
        "risk_assessment": shown.map(|assessment| json!({
            "score": assessment.score,
            "level": assessment.level,
            "reasons": assessment.reasons,
            "findings": assessment.findings.iter().map(|f| json!({ "code": f.code, "quote": plain(&f.quote) })).collect::<Vec<_>>(),
            "threshold": config.risk_threshold,
            "holds": crate::policy::score_holds(assessment.score, config.risk_threshold),
        })),
        "brain_error": u.brain_error,
        "no_summarizer": app.brain().backend == Backend::None,
        "notes_kind": u.notes_kind,
        "notes_url": u.notes_url.as_deref().filter(|l| l.starts_with("https://")),
        "has_notes_url": u.notes_url.is_some(),
        "breaking": u.breaking.iter().map(|q| plain(q)).collect::<Vec<_>>(),
        "image_ref": u.image_ref,
        "before": short(&u.from_image),
        "after": short(&u.to_image),
        "applied_at": u.applied().then_some(u.applied_at),
        "detected_at": u.detected_at,
        "checkpoints": checkpoints,
        "verification": verification(&u),
        "current_version": u.to_version.clone().unwrap_or_else(|| short(&u.to_image)),
        "restore_version": u.from_version.clone().unwrap_or_else(|| short(&u.from_image)),
        "log_excerpt": u.log_excerpt.as_deref().filter(|l| !l.is_empty()),
        "guards": if matches!(u.status.as_str(), "pending" | "held") { update::guards(&app, &u) } else { Vec::new() },
        "maturing_seconds": update::maturing_seconds(&app, &u),
        "hard_stops": hard_stops(&app, &u, excluded),
        "pinned": pinned && matches!(u.status.as_str(), "pending" | "held"),
        "decisions": app.store.decisions(Some(u.id), None, None, 50)?.iter().map(super::history::decision).collect::<Vec<_>>(),
    });
    reply(&app, data)
}

/// The actions that fit the state of the update. The dated snooze is the
/// default defer action (#5); the indefinite hold stays reachable through
/// the API/CLI and its release, but the page no longer offers it. A skipped
/// or snoozed update offers no apply: it must be proposed again first, so
/// the backup and never-lane hard stops keep their meaning.
fn actions(app: &App, u: &Update, previous: bool, excluded: bool) -> Vec<&'static str> {
    let stale = app.config().backup_command.is_some()
        && update::stateful(app, &u.key)
        && !update::backup_fresh(app, &u.key);
    match u.status.as_str() {
        "pending" if excluded => vec!["snooze", "skip"],
        "held" if excluded => vec!["release", "snooze", "skip"],
        "pending" => vec![if stale { "backup" } else { "apply" }, "snooze", "skip"],
        "held" => vec![if stale { "backup" } else { "apply" }, "release", "snooze", "skip"],
        "snoozed" => vec!["unsnooze", "skip"],
        "skipped" => vec!["unskip"],
        _ if previous => vec!["rollback"],
        _ => Vec::new(),
    }
}

/// Whether the apply path would refuse this service, by its settings or its container label.
async fn excluded(app: &App, u: &Update) -> bool {
    let configured = app.config().services.get(&u.key).and_then(|s| s.lane).unwrap_or(app.config().default_lane);
    let running = match u.key.split_once('/') {
        Some((project, _)) => docker::project_containers(project).await.unwrap_or_default(),
        None => Vec::new(),
    };
    let lane = running.iter().find(|c| c.key() == u.key).map_or(configured, |c| update::lane(app, c));
    lane == crate::policy::Lane::Never || app.config().services.get(&u.key).is_some_and(|s| s.ignore)
}

/// What force can never cross, named so the dialog shows it as blocking.
fn hard_stops(app: &App, u: &Update, excluded: bool) -> Vec<&'static str> {
    let mut stops = Vec::new();
    if update::stateful(app, &u.key) && !update::backup_fresh(app, &u.key) {
        stops.push("no fresh backup");
    }
    if excluded {
        stops.push("excluded lane");
    }
    stops
}

/// A quote from release notes, without its Markdown link targets.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(middle) = rest.find("](") {
        let Some(end) = rest[middle..].find(')') else { break };
        let Some(start) = rest[..middle].rfind('[') else { break };
        out.push_str(&rest[..start]);
        out.push_str(&rest[start + 1..middle]);
        rest = &rest[middle + end + 1..];
    }
    out.push_str(rest);
    out
}

#[derive(serde::Deserialize, Default)]
pub(super) struct ActBody {
    /// Optional rollback reason, journaled in the decisions audit (#8).
    #[serde(default)]
    reason: Option<String>,
}

pub(super) async fn act(
    State(app): State<Arc<App>>,
    Path((id, action)): Path<(i64, String)>,
    headers: HeaderMap,
    body: Option<Json<ActBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let actor = actor(&app, &headers);
    match action.as_str() {
        "hold" => update::set_held(&app, id, true, actor)?,
        "release" => update::set_held(&app, id, false, actor)?,
        "backup" => update::back_up_and_apply(app, id, actor),
        // Slow: the page shows the progress instead of waiting. What can be refused is checked first.
        "apply" | "rollback" => {
            if action == "apply"
                && let Err(e) = update::preflight(&app, id).await
            {
                update::not_applied(&app, id, actor, &e)?;
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
            let rollback_reason = body
                .and_then(|Json(b)| b.reason)
                .map(|r| r.trim().chars().take(500).collect::<String>())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "asked by the owner".to_string());
            tokio::spawn(async move {
                let result = if action == "apply" {
                    update::apply(&app, id, actor).await
                } else {
                    update::rollback(&app, id, &rollback_reason, actor).await
                };
                if let Err(e) = result {
                    eprintln!("{action} {id}: {e:#}");
                }
            });
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(serde::Deserialize, Default)]
pub(super) struct ForceBody {
    reason: Option<String>,
    /// The guards the dialog showed: nothing gets crossed that was not on screen.
    #[serde(default)]
    guards: Vec<String>,
}

/// POST /api/update/{id}/force {reason, guards} — a signed decision, CSRF like every POST.
/// The server computes the guards itself; the client's list only proves they were shown.
/// A stale backup goes through backup-then-force: that guard is a hard stop, never crossed.
pub(super) async fn force(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Option<Json<ForceBody>>,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let actor = actor(&app, &headers);
    let Some(u) = app.store.update(id)? else {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_update));
    };
    let busy = app.backing_up.lock().unwrap_or_else(|p| p.into_inner()).contains(&id);
    if busy || !matches!(u.status.as_str(), "pending" | "held") {
        return Ok(error(StatusCode::CONFLICT, s().api_not_waiting));
    }
    let ForceBody { reason: given, guards: shown } = body.map(|Json(b)| b).unwrap_or_default();
    let stale = app.config().backup_command.is_some() && update::stateful(&app, &u.key) && !update::backup_fresh(&app, &u.key);
    let allowed = if stale { update::waiting(&app, id).await } else { update::preflight(&app, id).await };
    if let Err(e) = allowed {
        update::not_applied(&app, id, actor, &e)?;
        return Ok(error(StatusCode::UNPROCESSABLE_ENTITY, reason(&format!("{e:#}"))));
    }
    // The guards are read after the checks above, on the fresh row: the
    // signed decision must name every guard actually crossed, including
    // one that appeared (notes read, risk raised) while preflight ran.
    let Some(u) = app.store.update(id)? else {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_update));
    };
    if !matches!(u.status.as_str(), "pending" | "held") {
        return Ok(error(StatusCode::CONFLICT, s().api_not_waiting));
    }
    let guards = update::guards(&app, &u);
    if guards.iter().any(|guard| !shown.iter().any(|seen| seen == guard)) {
        return Ok(error(StatusCode::CONFLICT, s().api_guards_changed));
    }
    // With no guard left to cross, this is a plain apply.
    let signed = !guards.is_empty();
    if signed {
        let why = given.as_deref().map(str::trim).filter(|r| !r.is_empty()).unwrap_or("force apply");
        update::journal(&app, NewDecision::new(action::FORCE, actor.clone()).update(id, &u.key).reason(why).guards(guards.iter().map(|g| g.to_string()).collect()));
        if u.status == "held" {
            update::journal(&app, NewDecision::new(action::RELEASE, actor.clone()).update(id, &u.key).reason("applied from hold"));
        }
    }
    if stale {
        update::back_up_and_force(app, id, actor, signed);
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    tokio::spawn(async move {
        let result = if signed { update::force(&app, id, actor).await } else { update::apply(&app, id, actor).await };
        if let Err(e) = result {
            eprintln!("force {id}: {e:#}");
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(serde::Deserialize, Default)]
pub(super) struct DeferBody {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    days: Option<i64>,
}

/// Shared shape of skip/unskip/snooze/unsnooze (#4, #5): CSRF like every
/// POST, human actor from the proxy identity, optional journaled reason,
/// refusals answered as 422 with the reason instead of a bare failure.
async fn defer(
    app: Arc<App>,
    id: i64,
    headers: HeaderMap,
    body: Option<Json<DeferBody>>,
    what: &str,
) -> Reply {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    if app.store.update(id)?.is_none() {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_update));
    }
    let actor = actor(&app, &headers);
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let outcome = match what {
        "skip" => update::skip(&app, id, actor, body.reason),
        "unskip" => update::unskip(&app, id, actor, body.reason),
        // A missing `days` is refused by the same validation as a wrong one.
        "snooze" => update::snooze(&app, id, body.days.unwrap_or(0), actor, body.reason),
        _ => update::unsnooze(&app, id, actor, body.reason),
    };
    Ok(match outcome {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &format!("{e:#}")),
    })
}

/// POST /api/update/{id}/skip {reason?} — refuse this version permanently.
pub(super) async fn skip(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Option<Json<DeferBody>>,
) -> Reply {
    defer(app, id, headers, body, "skip").await
}

/// POST /api/update/{id}/unskip {reason?} — propose a skipped version again.
pub(super) async fn unskip(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Option<Json<DeferBody>>,
) -> Reply {
    defer(app, id, headers, body, "unskip").await
}

/// POST /api/update/{id}/snooze {days, reason?} — 1, 7 or 30 days.
pub(super) async fn snooze(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Option<Json<DeferBody>>,
) -> Reply {
    defer(app, id, headers, body, "snooze").await
}

/// POST /api/update/{id}/unsnooze {reason?} — propose it again now.
pub(super) async fn unsnooze(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Option<Json<DeferBody>>,
) -> Reply {
    defer(app, id, headers, body, "unsnooze").await
}

#[cfg(test)]
mod tests {
    #[test]
    fn links_keep_only_their_text() {
        assert_eq!(super::plain("fix ([GHSA-1](https://x.test/a)), see [b](u) [c]"), "fix (GHSA-1), see b [c]");
    }
}
