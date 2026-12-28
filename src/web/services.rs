//! Every service Dozy sees, and what it lacks to judge it.

use super::layout::{Page, layout, when, word};
use super::queries::{is_blind, needs_attention, source_of};
use super::widgets::{search, tabs};
use crate::notify::name;
use crate::store::Known;
use crate::{App, now};
use axum::extract::{Query, State};
use maud::html;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn services(State(app): State<Arc<App>>, Query(query): Query<HashMap<String, String>>) -> Page {
    let at = now();
    let tab = query.get("tab").map(String::as_str).unwrap_or("all");
    let known = app.store.known()?;
    let blind = |s: &&Known| is_blind(&app, s);
    let total_blind = known.iter().filter(blind).count();
    let q = query.get("q").map_or("", |q| q.trim()).to_lowercase();
    let newer = app.store.new_tags(false)?;
    let content = html! {
        h1 { "Services" }
        p class="lede" { "Ce que Dozy voit, et ce qui lui manque pour juger." }
        (search("/services", tab, &q))
        (tabs("/services", tab, &[("all", &format!("Tous ({})", known.len())), ("blind", &format!("Angles morts ({total_blind})")), ("newer", &format!("Nouvelles versions ({})", newer.len()))]))
        table {
            thead { tr { th { "Service" } th { "État" } th { "Preuve de santé" } th { "Source des notes" } } }
            tbody {
                @for s in known.iter().filter(|s| (tab != "blind" || blind(s)) && (tab != "newer" || newer.iter().any(|t| t.key == s.key)) && s.key.to_lowercase().contains(&q)) {
                    tr {
                        td {
                            b { a href=(format!("/service/{}", s.key)) { (name(&s.key)) } }
                            span class="sub mono" { (&s.image_ref) }
                            @if let Some(t) = newer.iter().find(|t| t.key == s.key) { span class="pill warn" { (t.latest) " disponible" } }
                        }
                        td { span class="pill" { (word(&s.state)) } }
                        td data-l="Preuve" {
                            @if app.config.services.get(&s.key).is_some_and(|c| c.probe.is_some()) { "Sonde HTTP" }
                            @else if !s.health.is_empty() { "Healthcheck" }
                            @else { span class="pill warn" { "Aucune" } }
                        }
                        td data-l="Notes" class="mono" {
                            @let verified = app.store.source(&s.key)?;
                            @match (source_of(&app, s), verified.as_ref().map(|v| v.kind.as_str())) {
                                (Some(repo), _) => (repo),
                                (None, Some("local")) => "Image bâtie ici",
                                (None, Some("pinned")) => "Image figée",
                                (None, Some("none")) => span class="pill warn" { "Aucune trouvée" },
                                (None, _) => span class="pill warn" { "À déclarer" },
                            }
                            @if let Some(v) = &verified { span class="sub" { "revu " (when(v.checked_at)) } }
                        }
                    }
                }
            }
        }
        p class="note more" { "Ouvre un service pour voir son journal et changer ses réglages." }
    };
    let needs = needs_attention(&app.store.since(at - 3 * 86400)?, at).len();
    Ok(layout(&app, "/services", "Services", needs, content))
}
