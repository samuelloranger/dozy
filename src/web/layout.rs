//! The frame around every page, and the small pieces of text they all share.

use super::assets::{head_links, owl_url};
use crate::App;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{Local, TimeZone};
use maud::{DOCTYPE, Html as Markup, html};

pub(super) struct Failure(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Failure(e.into())
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        eprintln!("page: {:#}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, "Page indisponible. Voir le journal de Dozy.").into_response()
    }
}
pub(super) type Page = Result<Markup, Failure>;

pub(super) fn clock(at: i64) -> String {
    Local.timestamp_opt(at, 0).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

pub(super) fn when(at: i64) -> String {
    let Some(time) = Local.timestamp_opt(at, 0).single() else { return String::new() };
    match (time.date_naive() - Local::now().date_naive()).num_days() {
        0 => time.format("%H:%M").to_string(),
        -1 => time.format("hier %H:%M").to_string(),
        1 => time.format("demain %H:%M").to_string(),
        _ => time.format("%Y-%m-%d %H:%M").to_string(),
    }
}

/// Docker's and the summarizer's words, said in French.
pub(super) fn word(code: &str) -> &str {
    match code {
        "running" => "en marche",
        "exited" => "arrêté",
        "restarting" => "redémarre",
        "created" => "créé",
        "paused" => "en pause",
        "dead" => "mort",
        "healthy" => "en santé",
        "unhealthy" => "en échec",
        "starting" => "démarre",
        "none" => "aucun",
        "low" => "faible",
        "high" => "élevé",
        other => other,
    }
}

/// A quote from release notes, without its Markdown link targets.
pub(super) fn plain(text: &str) -> String {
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

pub(super) fn pill(status: &str) -> Markup {
    let (class, label) = match status {
        "ok" => ("pill pos", "Saine"),
        "untested" => ("pill", "Stable, non testée"),
        "watching" => ("pill", "Sous surveillance"),
        "failed" => ("pill neg", "Échec"),
        "stopped" => ("pill", "Arrêtée à la main"),
        "superseded" => ("pill", "Remplacée"),
        "pending" => ("pill warn", "Attend ton OK"),
        "held" => ("pill", "Gardée en attente"),
        "applying" => ("pill", "En cours"),
        "rolled_back" => ("pill neg", "Revenue en arrière"),
        "done" => ("pill", "Tâche terminée"),
        "scheduled" => ("pill", "Prévue"),
        other => ("pill", other),
    };
    html! { span class=(class) { (label) } }
}

const NAV: [(&str, &str, &str, &str); 4] = [
    ("/", "La relève", "La relève", "M3 18h18M6 18a6 6 0 0 1 12 0M12 5v3"),
    ("/updates", "Mises à jour", "Mises à jour", "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"),
    ("/services", "Services", "Services", "M21 8 12 3 3 8v8l9 5 9-5zM3 8l9 5 9-5M12 13v8"),
    ("/settings", "Réglages", "Réglages", "M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0M14 4v4M8 10v4M16 16v4"),
];

pub(super) fn layout(app: &App, active: &str, title: &str, needs: usize, content: Markup) -> Markup {
    let icon = |path: &str| html! { svg class="i" viewBox="0 0 24 24" aria-hidden="true" { path d=(path) {} } };
    let checked = app.store.meta("last_event_at").ok().flatten().and_then(|v| v.parse::<i64>().ok());
    html! {
        (DOCTYPE)
        html lang="fr" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) " · Dozy" }
                link rel="icon" href=(owl_url()) type="image/svg+xml";
                (head_links())
            }
            body {
                div class="frame" {
                    div class="brand" { img src=(owl_url()) alt="" width="30" height="30"; "Dozy" }
                    div class="top" {
                        span class="stamp" {
                            @if let Some(at) = checked { "Dernier passage à " (when(at)) } @else { "Aucun passage encore" }
                        }
                        span class="stamp" {
                            @if let Some(at) = &app.config.update_at { "Mises à jour chaque jour à " (at) }
                            @else { "Observateur : Dozy ne modifie rien" }
                        }
                    }
                    nav class="side" aria-label="Principal" {
                        @for (href, label, _, path) in NAV {
                            a href=(href) aria-current=[(href == active).then_some("page")] {
                                (icon(path)) (label)
                                @if href == "/" && needs > 0 { span class="count" { (needs) } }
                            }
                        }
                    }
                    main class="sheet" { (content) }
                }
                nav class="tabbar" aria-label="Principal" {
                    @for (href, _, short, path) in NAV {
                        a href=(href) aria-current=[(href == active).then_some("page")] { (icon(path)) (short) }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn links_keep_only_their_text() {
        assert_eq!(super::plain("fix ([GHSA-1](https://x.test/a)), see [b](u) [c]"), "fix (GHSA-1), see b [c]");
    }
}
