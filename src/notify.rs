//! ntfy messages: one digest a day, plus an immediate one when an update fails.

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
    match code {
        "out of memory" => "mémoire épuisée",
        "restart loop" => "redémarre en boucle",
        "healthcheck unhealthy" => "healthcheck en échec",
        "exited on its own" => "s’est arrêté tout seul",
        "probe failing" => "la sonde ne répond plus",
        "removed" => "service supprimé",
        "seen late" => "vue trop tard pour couvrir la fenêtre",
        "approval required" => "attend ton OK",
        "major version" => "version majeure",
        "breaking changes" => "changement cassant",
        "no fresh backup" => "pas de sauvegarde récente",
        "backup failed" => "la sauvegarde a échoué, le détail est dans le journal de Dozy",
        "no summary" => "résumé indisponible",
        "apply failed" => "la mise à jour n’a pas pu s’appliquer",
        "never started" => "le conteneur n’a jamais démarré",
        "maturing" => "laissée mûrir",
        "found on request" => "trouvée à ta demande",
        "interrupted" => "interrompue, puis réparée",
        "not waiting" => "cette mise à jour n’attend plus",
        "changed since" => "le service a changé depuis la vérification",
        "excluded" => "service exclu des mises à jour",
        "shutting down" => "Dozy redémarre, réessaie dans un instant",
        "asked by the owner" => "à ta demande",
        other => other,
    }
}

async fn send_ntfy(app: &App, title: &str, message: &str, priority: u8, path: &str) -> Result<()> {
    let Some(ntfy) = &app.config.ntfy else {
        return Ok(());
    };
    let mut body = json!({"topic": ntfy.topic, "title": title, "message": message, "priority": priority,
        "tags": ["owl"]});
    if let Some(url) = &app.config.public_url {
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
    if app.config.ntfy.is_some() {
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
                    problems.push(format!("push : {} en échec", report.failed));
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
    let after = if u.status == "rolled_back" {
        "L’ancienne image est remise."
    } else if u.reason.as_deref() == Some("interrupted") && u.last_error.is_some() {
        "La remise en route a échoué : vérifie le service maintenant."
    } else if matches!(u.reason.as_deref(), Some("interrupted" | "apply failed")) {
        "L’ancienne image est remise."
    } else if crate::docker::image(&u.from_image).await.is_ok() {
        "Rien n’a été annulé : « Revenir à la version précédente » est sur la page."
    } else {
        "Rien n’a été annulé, et l’ancienne image n’est plus là."
    };
    let message =
        format!("{} {} : {}. {after}", name(&u.key), version(u), reason(u.reason.as_deref().unwrap_or("échec")));
    send(app, "Dozy : une mise à jour a échoué", &message, 4, &format!("/update/{}", u.id)).await
}

/// The backup job reported an error, yet left a recent dump of the service being updated.
pub async fn backup_incomplete(app: &App, u: &Update) -> Result<()> {
    let message = format!(
        "{} : sa sauvegarde est faite et la mise à jour suit, mais la tâche a signalé une erreur ailleurs. \
         Le détail est dans le journal de Dozy.",
        name(&u.key)
    );
    send(app, "Dozy : sauvegarde incomplète", &message, 4, &format!("/update/{}", u.id)).await
}

pub async fn deployed(app: &App, name: &str, outcome: &Result<String>) -> Result<()> {
    match outcome {
        Ok(state) if state == "no change" => {
            send(app, "Dozy : déploiement sans effet", &format!("{name} : aucune image n’a changé."), 3, "/").await
        }
        Ok(_) => send(app, "Dozy : déploiement réussi", &format!("{name} est en santé."), 3, "/").await,
        Err(e) => send(app, "Dozy : déploiement en échec", &format!("{name} : {e:#}"), 4, "/").await,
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

/// Title, text and priority of the daily message.
pub fn compose(updates: &[Update], brain_on: bool) -> (String, String, u8) {
    // Finished one-shot jobs are part of an application's update, not news of their own.
    let updates: Vec<Update> = updates.iter().filter(|u| !matches!(u.status.as_str(), "done" | "superseded")).cloned().collect();
    let updates = updates.as_slice();
    let with = |status: &str| updates.iter().filter(|u| u.status == status).collect::<Vec<_>>();
    let mut failed = with("failed");
    failed.extend(with("rolled_back"));
    let mut waiting = with("pending");
    waiting.retain(|u| !u.scheduled());
    let title = match failed.len() {
        0 if !waiting.is_empty() => format!("Dozy : {} en attente", waiting.len()),
        0 => "Dozy : rien à régler".to_string(),
        1 => "Dozy : 1 échec".to_string(),
        n => format!("Dozy : {n} échecs"),
    };
    if updates.is_empty() {
        return (title, "Aucune mise à jour depuis hier.".into(), 2);
    }
    let mut lines = vec![format!(
        "{} mise(s) à jour : {} saine(s), {} non testée(s), {} sous surveillance, {} en échec, {} en attente.",
        updates.len(),
        with("ok").len(),
        with("untested").len(),
        with("watching").len(),
        failed.len(),
        waiting.len()
    )];
    // Failures first, then what the notes call risky.
    let mut ordered: Vec<&Update> = updates.iter().collect();
    ordered.sort_by_key(|u| {
        (!matches!(u.status.as_str(), "failed" | "rolled_back"), u.status != "pending", u.risk.as_deref() != Some("high"))
    });
    for u in ordered.iter().take(10) {
        let mut line = format!("• {} {}", name(&u.key), version(u));
        if matches!(u.status.as_str(), "failed" | "rolled_back") {
            line.push_str(&format!(" : {}", reason(u.reason.as_deref().unwrap_or("échec"))));
            if u.status == "rolled_back" {
                line.push_str(", ancienne image remise");
            }
        } else if u.status == "pending" {
            line.push_str(&format!(" : en attente ({})", reason(u.reason.as_deref().unwrap_or("approval required"))));
        } else if let Some(summary) = &u.summary {
            line.push_str(&format!(" : {summary}"));
        } else if u.notes_kind.as_deref() == Some("none") {
            line.push_str(" : aucune note trouvée");
        }
        lines.push(clip(&line, 280));
    }
    if ordered.len() > 10 {
        lines.push(format!("… et {} autre(s).", ordered.len() - 10));
    }
    let broken = updates.iter().filter(|u| u.brain_error.is_some()).count();
    if brain_on && broken > 0 {
        lines.push(format!("Résumé indisponible pour {broken} mise(s) à jour."));
    }
    let priority = if failed.is_empty() { 3 } else { 4 };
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
    let (title, mut message, mut priority) = compose(&updates, app.brain.backend != Backend::None);
    let tags = app.store.new_tags(true)?;
    if !tags.is_empty() {
        let list: Vec<String> =
            tags.iter().take(8).map(|t| {
                let major = if crate::policy::major_bump(Some(&t.current), Some(&t.latest)) { " (majeure)" } else { "" };
                format!("{} {} → {}{major}", name(&t.key), t.current, t.latest)
            }).collect();
        message.push_str(&format!("\nNouvelles versions (à changer dans le compose) : {}", list.join(", ")));
    }
    let failed_deploys = app.store.deploys(since)?.iter().filter(|d| d.outcome.as_deref() == Some("failed")).count();
    if failed_deploys > 0 {
        message.push_str(&format!("\n{failed_deploys} déploiement(s) en échec."));
        priority = 4;
    }
    send(app, &title, &message, priority, "/").await?;
    app.store.tags_announced()?;
    app.store.set_meta("last_digest_at", &now.to_string())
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
        assert_eq!((title.as_str(), priority), ("Dozy : 1 échec", 4));
        assert!(text.find("• b 1 → 2").unwrap() < text.find("• a 1 → 2").unwrap());
        assert!(compose(&[], false).1.contains("Aucune mise à jour"));
    }
}
