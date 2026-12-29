//! One update: what changes, the checkpoints, the proof, and the actions that fit its state.

use super::security::{actor, refused};
use super::shell::{Reply, error, reply};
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
    let Some(u) = app.store.update(id)? else {
        return Ok(error(StatusCode::NOT_FOUND, s().api_unknown_update));
    };
    let config = app.config();
    let offsets = config.checkpoint_seconds()?;
    let previous = docker::image(&u.from_image).await.is_ok();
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
    let excluded = matches!(u.status.as_str(), "pending" | "held") && excluded(&app, &u).await;
    let data = json!({
        "id": u.id,
        "name": name(&u.key),
        "version": version(&u),
        "state": u.status,
        "status": if u.scheduled() { "scheduled" } else { &u.status },
        "busy": busy,
        "actions": if busy { Vec::new() } else { actions(&app, &u, previous, excluded) },
        "reason": u.reason.as_deref().map(reason),
        "last_error": u.last_error.as_deref().filter(|_| !busy).map(reason),
        "summary": u.summary,
        "risk": u.risk,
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
        "log_excerpt": u.log_excerpt.as_deref().filter(|l| !l.is_empty()),
        "guards": if matches!(u.status.as_str(), "pending" | "held") { update::guards(&app, &u) } else { Vec::new() },
        "maturing_seconds": update::maturing_seconds(&app, &u),
        "hard_stops": hard_stops(&app, &u, excluded),
        "decisions": app.store.decisions(Some(u.id), None, None, 50)?.iter().map(super::history::decision).collect::<Vec<_>>(),
    });
    reply(&app, data)
}

/// The actions that fit the state of the update.
fn actions(app: &App, u: &Update, previous: bool, excluded: bool) -> Vec<&'static str> {
    let stale = app.config().backup_command.is_some()
        && update::stateful(app, &u.key)
        && !update::backup_fresh(app, &u.key);
    match u.status.as_str() {
        "pending" if excluded => vec!["hold"],
        "held" if excluded => vec!["release"],
        "pending" => vec![if stale { "backup" } else { "apply" }, "hold"],
        "held" => vec![if stale { "backup" } else { "apply" }, "release"],
        "watching" | "failed" | "ok" | "untested" if previous => vec!["rollback"],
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

pub(super) async fn act(State(app): State<Arc<App>>, Path((id, action)): Path<(i64, String)>, headers: HeaderMap) -> Reply {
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
            tokio::spawn(async move {
                let result = if action == "apply" {
                    update::apply(&app, id, actor).await
                } else {
                    update::rollback(&app, id, "asked by the owner", actor).await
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
    let guards = update::guards(&app, &u);
    if guards.iter().any(|guard| !shown.iter().any(|seen| seen == guard)) {
        return Ok(error(StatusCode::CONFLICT, s().api_guards_changed));
    }
    let stale = app.config().backup_command.is_some() && update::stateful(&app, &u.key) && !update::backup_fresh(&app, &u.key);
    let allowed = if stale { update::waiting(&app, id).await } else { update::preflight(&app, id).await };
    if let Err(e) = allowed {
        update::not_applied(&app, id, actor, &e)?;
        return Ok(error(StatusCode::UNPROCESSABLE_ENTITY, reason(&format!("{e:#}"))));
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

#[cfg(test)]
mod tests {
    #[test]
    fn links_keep_only_their_text() {
        assert_eq!(super::plain("fix ([GHSA-1](https://x.test/a)), see [b](u) [c]"), "fix (GHSA-1), see b [c]");
    }
}
