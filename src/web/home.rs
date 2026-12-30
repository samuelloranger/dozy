//! The morning report: what needs a decision, what happened overnight, what Dozy cannot judge.

use super::night::night;
use super::queries::{current_updates, has_proof, is_blind, lacks_notes, needs_attention};
use super::shell::{Reply, deploy, reply, risk_badge, row, verification};
use crate::notify::{name, reason, version};
use crate::store::{Known, Update};
use crate::{App, now};
use axum::extract::State;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) async fn home(State(app): State<Arc<App>>) -> Reply {
    crate::update::expire_deferrals(&app)?;
    let at = now();
    let updates = current_updates(&app, at)?;
    let recent: Vec<Update> =
        updates.iter().filter(|u| u.happened() && u.status != "superseded" && (u.applied_at >= at - 86400 || u.status == "watching")).cloned().collect();
    let attention = needs_attention(&updates, at);
    let verdicts: Vec<&Update> = updates
        .iter()
        .filter(|u| matches!(u.status.as_str(), "ok" | "untested") && u.decided_at.is_some_and(|d| d >= at - 86400))
        .collect();
    let known = app.store.known()?;
    let blind: Vec<&Known> = known.iter().filter(|s| is_blind(&app, s)).collect();
    let deploys = app.store.deploys(at - 3 * 86400)?;
    let failed_deploys = deploys.iter().filter(|d| d.outcome.as_deref() == Some("failed")).count();
    let checking = super::check::checking(&app, None) || app.running.try_lock().is_err();
    let checked_at = app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok());
    let check_report = app.store.meta("check_report")?;
    let count = |status: &str| recent.iter().filter(|u| u.status == status).count();
    // Rollback straight from the card (#8), offered only when it would be accepted.
    let running = if attention.is_empty() {
        Default::default()
    } else {
        // Docker not answering hides the button; the rest of the page still loads.
        crate::update::containers(&app).await.unwrap_or_else(|e| {
            eprintln!("containers: {e:#}");
            Default::default()
        })
    };
    let mut attention_items = Vec::new();
    for u in &attention {
        let can_rollback = crate::update::can_roll_back(u, &running).await;
        let short = |image: &str| image.trim_start_matches("sha256:").chars().take(12).collect::<String>();
        attention_items.push(json!({
            "id": u.id,
            "key": u.key,
            "name": name(&u.key),
            "version": version(u),
            "status": u.status,
            "reason": reason(u.reason.as_deref().unwrap_or("")),
            "risk": risk_badge(u),
            "verification": verification(u),
            "can_rollback": can_rollback,
            "current_version": u.to_version.clone().unwrap_or_else(|| short(&u.to_image)),
            "restore_version": u.from_version.clone().unwrap_or_else(|| short(&u.from_image)),
        }));
    }
    let blind_service = |s: &&Known| json!({ "name": name(&s.key), "proof": has_proof(&app, s), "notes": !lacks_notes(&app, s) });
    let data = json!({
        "checking": checking,
        "check": checked_at.filter(|t| at - t < 3600).zip(check_report).map(|(at, report)| json!({ "at": at, "report": report })),
        "attention": attention_items,
        "failed_deploys": failed_deploys,
        "deploys": deploys.iter().map(deploy).collect::<Vec<_>>(),
        "scheduled": updates.iter().filter(|u| u.scheduled()).map(row).collect::<Vec<_>>(),
        "recent": {
            "items": recent.iter().map(row).collect::<Vec<_>>(),
            "seen": recent.len(),
            "ok": count("ok"),
            "untested": count("untested"),
            "watching": count("watching"),
            "failed": count("failed") + count("rolled_back"),
            "rolled_back": count("rolled_back"),
        },
        "night": night(&updates, &app.config().checkpoint_seconds()?, at),
        "blind": { "total": blind.len(), "first": blind.iter().take(6).map(blind_service).collect::<Vec<Value>>() },
        "verdicts": verdicts.iter().map(|u| row(u)).collect::<Vec<_>>(),
        // Reminder before expiry (#6): pins lapsing within the week.
        "pins_expiring": app.store.pins(at)?.into_iter()
            .filter(|p| p.until <= at + crate::update::PIN_REMIND_WITHIN)
            .map(|p| json!({ "key": p.key, "name": name(&p.key), "until": p.until, "reason": p.reason }))
            .collect::<Vec<_>>(),
    });
    reply(&app, data)
}
