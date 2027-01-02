//! ntfy messages: one digest a day, plus an immediate one when an update fails.

use crate::risk::Level;
use crate::i18n::{fill, s};
use crate::App;
use crate::config::Backend;
use crate::store::Update;
use anyhow::{Result, bail};
use serde_json::json;

pub fn name(key: &str) -> &str {
    match key.split_once('/') {
        Some((project, service)) if project == service => project,
        _ => key,
    }
}

pub fn version(u: &Update) -> String {
    match (&u.from_version, &u.to_version) {
        (Some(a), Some(b)) if a != b => format!("{a} → {b}"),
        _ => {
            let short = |id: &str| id.trim_start_matches("sha256:").chars().take(7).collect::<String>();
            format!("{} → {}", short(&u.from_image), short(&u.to_image))
        }
    }
}

pub fn reason(code: &str) -> &str {
    let s = s();
    match code {
        "out of memory" => s.reason_out_of_memory,
        "restart loop" => s.reason_restart_loop,
        "healthcheck unhealthy" => s.reason_healthcheck,
        "exited on its own" => s.reason_exited,
        "probe failing" => s.reason_probe,
        "removed" => s.reason_removed,
        "seen late" => s.reason_seen_late,
        "approval required" => s.reason_approval,
        "major version" => s.reason_major,
        "breaking changes" => s.reason_breaking,
        "no fresh backup" => s.reason_no_backup,
        "backup failed" => s.reason_backup_failed,
        "no summary" => s.reason_no_summary,
        "apply failed" => s.reason_apply_failed,
        "never started" => s.reason_never_started,
        "maturing" => s.reason_maturing,
        "found on request" => s.reason_found_on_request,
        "interrupted" => s.reason_interrupted,
        "not waiting" => s.reason_not_waiting,
        "changed since" => s.reason_changed_since,
        "excluded" => s.reason_excluded,
        "shutting down" => s.reason_shutting_down,
        "asked by the owner" => s.reason_asked,
        "failed" => s.reason_failed,
        "skipped" => s.reason_skipped,
        "snoozed" => s.reason_snoozed,
        "snooze expired" => s.reason_snooze_expired,
        "pinned" => s.reason_pinned,
        "risk score" => s.reason_risk_score,
        "unknown risk" => s.reason_unknown_risk,
        "restarted" => s.reason_restarted,
        "healthcheck starting" => s.reason_health_starting,
        "probe not answering" => s.reason_probe_not_answering,
        "log errors" => s.reason_log_errors,
        "not running" => s.reason_not_running,
        "stopped" => s.reason_stopped,
        "verified" => s.reason_verified,
        other => other,
    }
}

async fn send_ntfy(app: &App, title: &str, message: &str, priority: u8, path: &str) -> Result<()> {
    let Some(ntfy) = &app.config().ntfy else {
        return Ok(());
    };
    let mut body = json!({"topic": ntfy.topic, "title": title, "message": message, "priority": priority,
        "tags": ["owl"]});
    if let Some(url) = &app.config().public_url {
        body["click"] = json!(format!("{}{path}", url.trim_end_matches('/')));
    }
    let mut request = app.http.post(&ntfy.url).timeout(std::time::Duration::from_secs(15)).json(&body);
    if let Some(token) = ntfy.token.read()? {
        request = request.bearer_auth(token);
    }
    let response = request.send().await?;
    if !response.status().is_success() {
        bail!("ntfy answered {}", response.status());
    }
    Ok(())
}

/// A digest is retried until `send` succeeds, so one channel working is enough to call it sent;
/// every channel failing returns an error so the caller retries.
fn conclude(channels: usize, delivered: usize, problems: Vec<String>) -> Result<()> {
    if channels == 0 {
        bail!("no [ntfy] section in the configuration");
    }
    if delivered > 0 || problems.is_empty() {
        Ok(())
    } else {
        bail!("{}", problems.join("; "))
    }
}

/// Sends to every configured channel. One failing channel does not stop the other; partial
/// failures are logged here, total failures come back as an error for the caller to log or retry.
async fn send(app: &App, title: &str, message: &str, priority: u8, path: &str) -> Result<()> {
    let mut channels = 0;
    let mut delivered = 0;
    let mut problems = Vec::new();
    if app.config().ntfy.is_some() {
        channels += 1;
        match send_ntfy(app, title, message, priority, path).await {
            Ok(()) => delivered += 1,
            Err(e) => problems.push(format!("ntfy : {e:#}")),
        }
    }
    if app.store.push_subscription_count()? > 0 {
        channels += 1;
        match crate::push::send(app, title, message, priority, path).await {
            Ok(report) => {
                if report.sent > 0 {
                    delivered += 1;
                }
                if report.failed > 0 {
                    problems.push(fill(s().notify_push_failed, &[("n", report.failed.to_string())]));
                }
            }
            Err(e) => problems.push(format!("push : {e:#}")),
        }
    }
    if delivered > 0 && !problems.is_empty() {
        eprintln!("notify: {}", problems.join("; "));
    }
    conclude(channels, delivered, problems)
}

pub async fn failure(app: &App, u: &Update) -> Result<()> {
    let s = s();
    let after = if u.status == "rolled_back" {
        s.notify_previous_restored
    } else if u.reason.as_deref() == Some("interrupted") && u.last_error.is_some() {
        s.notify_restart_failed
    } else if matches!(u.reason.as_deref(), Some("interrupted" | "apply failed")) {
        s.notify_previous_restored
    } else if crate::docker::image(&u.from_image).await.is_ok() {
        s.notify_not_undone_page
    } else {
        s.notify_not_undone_gone
    };
    let mut message =
        format!("{} {} : {}. {after}", name(&u.key), version(u), reason(u.reason.as_deref().unwrap_or("failed")));
    // A failed verification recommends the rollback in the notification
    // itself; the click lands on the update, one more click executes it.
    if u.rollback_recommended() && u.status != "rolled_back" {
        message.push(' ');
        message.push_str(s.notify_rollback_recommended);
    }
    send(app, s.notify_update_failed_title, &message, 4, &format!("/update/{}", u.id)).await
}

/// Verification came back degraded (#19): say why, recommend the rollback,
/// and link to the update where one click executes it. ntfy and Web Push
/// share this through `send`, like every other alert.
pub async fn verification(app: &App, u: &Update) -> Result<()> {
    let s = s();
    let mut message = fill(
        s.notify_verification_degraded,
        &[
            ("name", name(&u.key).to_string()),
            ("version", version(u)),
            ("reason", reason(u.verify_reason.as_deref().unwrap_or("failed")).to_string()),
        ],
    );
    message.push(' ');
    if u.status == "rolled_back" {
        message.push_str(s.notify_previous_restored);
    } else if u.rollback_recommended() {
        message.push_str(s.notify_rollback_recommended);
    }
    send(app, s.notify_verification_degraded_title, &message, 4, &format!("/update/{}", u.id)).await
}

/// A whole approved batch stopped on a failed step: say so, since it may
/// have run while nobody was looking. The rollback offer is on Home.
pub async fn batch_failed(app: &App, applied: usize, remaining: usize, error: &str) -> Result<()> {
    let message = fill(
        s().notify_batch_failed,
        &[
            ("applied", applied.to_string()),
            ("remaining", remaining.to_string()),
            ("error", error.to_string()),
        ],
    );
    send(app, s().notify_batch_failed_title, &message, 4, "/").await
}

/// The scheduled window arrived but revalidation dropped every step: the
/// approval ran nothing, and the owner hears why instead of silence.
pub async fn batch_dropped(app: &App, dropped: usize) -> Result<()> {
    let message = fill(
        s().notify_batch_dropped,
        &[("dropped", dropped.to_string())],
    );
    send(app, s().notify_batch_dropped_title, &message, 4, "/").await
}

/// The approval missed its window by more than a day and expired without running.
pub async fn batch_expired(app: &App, dropped: usize) -> Result<()> {
    let message = fill(
        s().notify_batch_expired,
        &[("dropped", dropped.to_string())],
    );
    send(app, s().notify_batch_expired_title, &message, 4, "/").await
}

/// The backup job reported an error, yet left a recent dump of the service being updated.
pub async fn backup_incomplete(app: &App, u: &Update) -> Result<()> {
    let message = fill(s().notify_backup_incomplete, &[("name", name(&u.key).to_string())]);
    send(app, s().notify_backup_incomplete_title, &message, 4, &format!("/update/{}", u.id)).await
}

pub async fn deployed(app: &App, name: &str, outcome: &Result<String>) -> Result<()> {
    match outcome {
        Ok(state) if state == "no change" => {
            send(app, s().notify_deploy_no_change_title, &fill(s().notify_deploy_no_change, &[("name", name.to_string())]), 3, "/").await
        }
        Ok(_) => send(app, s().notify_deploy_ok_title, &fill(s().notify_deploy_ok, &[("name", name.to_string())]), 3, "/").await,
        Err(e) => send(app, s().notify_deploy_failed_title, &format!("{name} : {e:#}"), 4, "/").await,
    }
}

/// At most `max` characters, ending on a sentence when one is close enough, else on a word.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max - 1).collect();
    match head.rfind(". ") {
        Some(end) if end > head.len() / 2 => head[..=end].to_string(),
        _ => format!("{}…", head.rsplit_once(' ').map_or(head.as_str(), |(words, _)| words)),
    }
}

/// The translated label of a risk level or reason code, for notifications.
pub fn risk_level_label(level: &str) -> &str {
    let s = s();
    match level {
        "medium" => s.risk_level_medium,
        "high" => s.risk_level_high,
        "unknown" => s.risk_level_unknown,
        _ => s.risk_level_low,
    }
}

pub fn risk_reason_label(code: &str) -> &str {
    let s = s();
    match code {
        "breaking" => s.risk_reason_breaking,
        "db_migration" => s.risk_reason_db_migration,
        "removed" => s.risk_reason_removed,
        "config_change" => s.risk_reason_config_change,
        "new_permissions" => s.risk_reason_new_permissions,
        "deprecated" => s.risk_reason_deprecated,
        "security_fix" => s.risk_reason_security_fix,
        "feature" => s.risk_reason_feature,
        "bugfix" => s.risk_reason_bugfix,
        "bugfix_only" => s.risk_reason_bugfix_only,
        "patch_release" => s.risk_reason_patch_release,
        "unclassified_notes" => s.risk_reason_unclassified_notes,
        "no_notes" => s.risk_reason_no_notes,
        "notes_unavailable" => s.risk_reason_notes_unavailable,
        "not_analyzed" => s.risk_reason_not_analyzed,
        "rebuild" => s.risk_reason_rebuild,
        "ai_high_risk" => s.risk_reason_ai_high_risk,
        "ai_breaking_quote" => s.risk_reason_ai_breaking_quote,
        other => other,
    }
}

/// One line's risk summary: level, score when known, main reason. Unknown is
/// said as unknown, never dressed up as low.
pub fn risk_summary(u: &Update) -> String {
    let assessment = u.risk_assessment();
    let reason = assessment.reasons.first().map_or("", |code| risk_reason_label(code));
    match assessment.score {
        Some(score) => fill(
            s().digest_risk,
            &[
                ("level", risk_level_label(assessment.level.as_str()).to_string()),
                ("score", score.to_string()),
                ("reason", reason.to_string()),
            ],
        ),
        None => fill(s().digest_risk_unknown, &[("reason", reason.to_string())]),
    }
}

/// Title, text and priority of the daily message.
pub fn compose(updates: &[Update], brain_on: bool) -> (String, String, u8) {
    // Finished one-shot jobs are part of an application's update, not news of their own.
    // Skipped and snoozed updates were deferred on purpose: not digest news.
    let updates: Vec<Update> =
        updates.iter().filter(|u| !matches!(u.status.as_str(), "done" | "superseded" | "skipped" | "snoozed")).cloned().collect();
    let updates = updates.as_slice();
    let with = |status: &str| updates.iter().filter(|u| u.status == status).collect::<Vec<_>>();
    let mut failed = with("failed");
    failed.extend(with("rolled_back"));
    let mut waiting = with("pending");
    waiting.retain(|u| !u.scheduled());
    let s = s();
    let title = match failed.len() {
        0 if !waiting.is_empty() => fill(s.digest_waiting_title, &[("n", waiting.len().to_string())]),
        0 => s.digest_nothing_title.to_string(),
        1 => s.digest_one_failed_title.to_string(),
        n => fill(s.digest_failed_title, &[("n", n.to_string())]),
    };
    if updates.is_empty() {
        return (title, s.digest_none.into(), 2);
    }
    let mut lines = vec![fill(
        s.digest_counts,
        &[
            ("total", updates.len().to_string()),
            ("ok", with("ok").len().to_string()),
            ("untested", with("untested").len().to_string()),
            ("watching", with("watching").len().to_string()),
            ("failed", failed.len().to_string()),
            ("waiting", waiting.len().to_string()),
        ],
    )];
    // Failures first, then waiting updates by risk: high, medium, unknown, low.
    let mut ordered: Vec<&Update> = updates.iter().collect();
    ordered.sort_by_key(|u| {
        (
            !matches!(u.status.as_str(), "failed" | "rolled_back"),
            u.status != "pending",
            u.risk_assessment().rank(),
            std::cmp::Reverse(u.risk_assessment().score.unwrap_or(-1)),
        )
    });
    for u in ordered.iter().take(10) {
        let mut line = format!("• {} {}", name(&u.key), version(u));
        if matches!(u.status.as_str(), "failed" | "rolled_back") {
            line.push_str(&format!(" : {}", reason(u.reason.as_deref().unwrap_or("failed"))));
            if u.status == "rolled_back" {
                line.push_str(s.digest_rolled_back);
            } else if u.rollback_recommended() {
                line.push_str(&fill(
                    s.digest_rollback_recommended,
                    &[("reason", reason(u.verify_reason.as_deref().unwrap_or("failed")).to_string())],
                ));
            }
        } else if u.rollback_recommended() {
            line.push_str(&fill(
                s.digest_rollback_recommended,
                &[("reason", reason(u.verify_reason.as_deref().unwrap_or("failed")).to_string())],
            ));
        } else if u.verify_verdict.as_deref() == Some("healthy") && u.status == "ok" {
            line.push_str(s.digest_verified);
        } else if u.status == "pending" {
            line.push_str(&format!(
                " : {} — {}",
                fill(s.digest_waiting_line, &[("reason", reason(u.reason.as_deref().unwrap_or("approval required")).to_string())]),
                risk_summary(u)
            ));
        } else if let Some(summary) = &u.summary {
            line.push_str(&format!(" : {summary}"));
        } else if u.notes_kind.as_deref() == Some("none") {
            line.push_str(&format!(" : {}", s.digest_no_notes));
        }
        // What waits already says it; the rest says it when it is worth a look. The summary
        // is cut to make room, never the risk.
        let risk = if u.status != "pending"
            && matches!(u.risk_assessment().level, Level::High | Level::Medium)
        {
            format!(" — {}", risk_summary(u))
        } else {
            String::new()
        };
        lines.push(clip(&line, 280_usize.saturating_sub(risk.chars().count()).max(40)) + &risk);
    }
    if ordered.len() > 10 {
        lines.push(fill(s.digest_more, &[("n", (ordered.len() - 10).to_string())]));
    }
    let broken = updates.iter().filter(|u| u.brain_error.is_some()).count();
    if brain_on && broken > 0 {
        lines.push(fill(s.digest_no_summary, &[("n", broken.to_string())]));
    }
    let priority = if failed.is_empty() && !updates.iter().any(|u| u.rollback_recommended()) { 3 } else { 4 };
    (title, lines.join("\n"), priority)
}

pub async fn digest(app: &App, now: i64) -> Result<()> {
    let since = app.store.meta("last_digest_at")?.and_then(|v| v.parse().ok()).unwrap_or(now - 86400);
    let mut updates = app.store.since(since)?;
    // What waits for the owner is repeated every day, however old.
    for old in app.store.waiting()?.into_iter().filter(|u| u.status == "pending") {
        if !updates.iter().any(|u| u.id == old.id) {
            updates.push(old);
        }
    }
    let (title, mut message, mut priority) = compose(&updates, app.brain().backend != Backend::None);
    let tags = app.store.new_tags(true)?;
    if !tags.is_empty() {
        let list: Vec<String> =
            tags.iter().take(8).map(|t| {
                let major = if crate::policy::major_bump(Some(&t.current), Some(&t.latest)) { s().digest_major } else { "" };
                format!("{} {} → {}{major}", name(&t.key), t.current, t.latest)
            }).collect();
        message.push_str(&format!("\n{}", fill(s().digest_new_versions, &[("list", list.join(", "))])))
    }
    // The reminder before a pin expires also rides the daily digest.
    let expiring: Vec<String> = app
        .store
        .pins(now)?
        .into_iter()
        .filter(|p| p.until <= now + 7 * 86400)
        .map(|p| format!("{} ({})", name(&p.key), crate::update::date_of(p.until)))
        .collect();
    if !expiring.is_empty() {
        message.push_str(&format!("\n{}", fill(s().digest_pins_expiring, &[("list", expiring.join(", "))])));
    }
    let failed_deploys = app.store.deploys(since)?.iter().filter(|d| d.outcome.as_deref() == Some("failed")).count();
    if failed_deploys > 0 {
        message.push_str(&format!("\n{}", fill(s().digest_failed_deploys, &[("n", failed_deploys.to_string())])));
        priority = 4;
    }
    send(app, &title, &message, priority, "/").await?;
    app.store.tags_announced()?;
    app.store.set_meta("last_digest_at", &now.to_string())
}

/// A pin expires within the week: remind before updates follow the lane again.
pub async fn pin_expiring(app: &App, pin: &crate::store::Pin) -> Result<()> {
    let message = fill(
        s().notify_pin_expiring,
        &[("name", name(&pin.key).to_string()), ("date", crate::update::date_of(pin.until))],
    );
    send(app, s().notify_pin_expiring_title, &message, 3, "/services").await
}

/// A newer Dozy exists. Notification only: applying waits for the owner's approval.
pub async fn self_update_available(app: &App, tag: &str) -> Result<()> {
    let message = fill(
        s().notify_self_update,
        &[("tag", tag.to_string()), ("current", crate::version::CURRENT.to_string())],
    );
    send(app, s().notify_self_update_title, &message, 3, "/settings").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_cut_between_words() {
        assert_eq!(clip("court", 20), "court");
        assert_eq!(clip("Une phrase entière. Une autre qui déborde largement", 30), "Une phrase entière.");
        assert_eq!(clip("des mots sans aucun point final ici", 22), "des mots sans aucun…");
    }

    #[test]
    fn a_partial_channel_success_is_logged_not_retried() {
        assert!(conclude(2, 1, vec!["ntfy : down".into()]).is_ok());
        assert!(conclude(1, 0, vec!["ntfy : down".into()]).is_err());
        assert!(conclude(2, 0, vec!["ntfy : down".into(), "push : x".into()]).is_err());
        assert!(conclude(0, 0, vec![]).is_err());
        // A stale subscription removed without delivering anything is still a finished digest.
        assert!(conclude(1, 0, vec![]).is_ok());
    }

    #[test]
    fn failures_come_first_and_an_empty_day_still_says_so() {
        let update = |key: &str, status: &str| Update {
            key: key.into(), status: status.into(), from_version: Some("1".into()), to_version: Some("2".into()),
            ..Default::default()
        };
        let (title, text, priority) = compose(&[update("a/a", "ok"), update("b/b", "failed")], true);
        assert_eq!((title.as_str(), priority), ("Dozy: 1 failure", 4));
        assert!(text.find("• b 1 → 2").unwrap() < text.find("• a 1 → 2").unwrap());
        assert!(compose(&[], false).1.contains("No updates"));
        // Waiting lines carry the risk summary, riskiest first, unknown named.
        let waiting = |key: &str, level: &str, score: Option<i64>, code: &str| Update {
            key: key.into(),
            status: "pending".into(),
            from_version: Some("1".into()),
            to_version: Some("2".into()),
            reason: Some("risk score".into()),
            risk_level: Some(level.into()),
            risk_score: score,
            risk_reasons: vec![code.into()],
            ..Default::default()
        };
        let (_, text, _) = compose(
            &[
                waiting("low/low", "low", Some(10), "bugfix_only"),
                waiting("unk/unk", "unknown", None, "no_notes"),
                waiting("high/high", "high", Some(85), "breaking"),
            ],
            false,
        );
        assert!(text.find("• high").unwrap() < text.find("• unk").unwrap(), "{text}");
        assert!(text.find("• unk").unwrap() < text.find("• low").unwrap(), "{text}");
        assert!(text.contains("risk high (85/100)"), "{text}");
        assert!(text.contains("risk unknown"), "{text}");
    }
}
