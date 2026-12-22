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
        "seen late" => "vue trop tard pour couvrir la fenêtre",
        other => other,
    }
}

async fn send(app: &App, title: &str, message: &str, priority: u8, path: &str) -> Result<()> {
    let Some(ntfy) = &app.config.ntfy else {
        bail!("no [ntfy] section in the configuration");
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

pub async fn failure(app: &App, u: &Update) -> Result<()> {
    let message = format!(
        "{} {} : {}. Dozy n’a rien changé.",
        name(&u.key),
        version(u),
        reason(u.reason.as_deref().unwrap_or("échec"))
    );
    send(app, "Dozy : une mise à jour a échoué", &message, 4, &format!("/update/{}", u.id)).await
}

/// Title, text and priority of the daily message.
pub fn compose(updates: &[Update], brain_on: bool) -> (String, String, u8) {
    let with = |status: &str| updates.iter().filter(|u| u.status == status).collect::<Vec<_>>();
    let failed = with("failed");
    let title = match failed.len() {
        0 => "Dozy : rien à régler".to_string(),
        1 => "Dozy : 1 échec".to_string(),
        n => format!("Dozy : {n} échecs"),
    };
    if updates.is_empty() {
        return (title, "Aucune mise à jour depuis hier.".into(), 2);
    }
    let mut lines = vec![format!(
        "{} mise(s) à jour : {} saine(s), {} non testée(s), {} sous surveillance, {} en échec.",
        updates.len(),
        with("ok").len(),
        with("untested").len(),
        with("watching").len(),
        failed.len()
    )];
    // Failures first, then what the notes call risky.
    let mut ordered: Vec<&Update> = updates.iter().collect();
    ordered.sort_by_key(|u| (u.status != "failed", u.risk.as_deref() != Some("high")));
    for u in ordered.iter().take(10) {
        let mut line = format!("• {} {}", name(&u.key), version(u));
        if u.status == "failed" {
            line.push_str(&format!(" : {}", reason(u.reason.as_deref().unwrap_or("échec"))));
        } else if let Some(summary) = &u.summary {
            line.push_str(&format!(" : {summary}"));
        } else if u.notes_kind.as_deref() == Some("none") {
            line.push_str(" : aucune note trouvée");
        }
        lines.push(line.chars().take(280).collect());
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
    let updates = app.store.since(since)?;
    let (title, message, priority) = compose(&updates, app.brain.backend != Backend::None);
    send(app, &title, &message, priority, "/").await?;
    app.store.set_meta("last_digest_at", &now.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
