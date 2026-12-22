//! The list of updates over a week.

use super::layout::{Page, layout};
use super::queries::needs_attention;
use super::widgets::{deploy_table, search, tabs, update_table};
use crate::store::Update;
use crate::{App, now};
use axum::extract::{Query, State};
use maud::html;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn history(State(app): State<Arc<App>>, Query(query): Query<HashMap<String, String>>) -> Page {
    let at = now();
    let tab = query.get("tab").map(String::as_str).unwrap_or("all");
    let updates = app.store.since(at - 7 * 86400)?;
    let q = query.get("q").map_or("", |q| q.trim()).to_lowercase();
    let shown: Vec<&Update> =
        updates.iter().filter(|u| (tab == "all" || u.status == tab) && u.key.to_lowercase().contains(&q)).collect();
    let deploys = app.store.deploys(at - 7 * 86400)?;
    let content = html! {
        h1 { "Mises à jour" }
        p class="lede" { (shown.len()) " résultat(s) sur les 7 derniers jours." }
        (search("/updates", tab, &q))
        (tabs("/updates", tab, &[("all", "Tout"), ("pending", "En attente"), ("failed", "Échecs"), ("watching", "En surveillance"), ("ok", "Saines"), ("deploys", "Déploiements")]))
        @if tab == "deploys" {
            @if deploys.is_empty() { div class="empty" { b { "Aucun déploiement" } "Ils arrivent par webhook." } }
            @else { (deploy_table(&deploys)) }
        } @else if shown.is_empty() {
            div class="empty" { b { "Aucune mise à jour ici" } "Elles apparaissent dès qu’une image change." }
        } @else {
            (update_table(&shown))
        }
    };
    Ok(layout(&app, "/updates", "Mises à jour", needs_attention(&updates, at).len(), content))
}
