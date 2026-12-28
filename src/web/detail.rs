//! One update: what changes, the checkpoints, the proof, and the buttons that act on it.

use super::layout::{Failure, layout, pill, plain, when, word};
use super::queries::needs_attention;
use super::security::csrf;
use super::widgets::button;
use crate::config::Backend;
use crate::docker;
use crate::notify::{name, reason, version};
use crate::store::{Checkpoint, Update};
use crate::{App, now, update};
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html as Markup, html};
use std::sync::Arc;

pub(super) async fn detail(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Result<Response, Failure> {
    let Some(u) = app.store.update(id)? else {
        return Ok((StatusCode::NOT_FOUND, "Mise à jour inconnue.").into_response());
    };
    let offsets = app.config.checkpoint_seconds()?;
    let previous = docker::image(&u.from_image).await.is_ok();
    let done = app.store.checkpoints(u.id)?;
    let busy = app.backing_up.lock().unwrap_or_else(|p| p.into_inner()).contains(&u.id);
    let content = html! {
        @if busy { meta http-equiv="refresh" content="5"; }
        p class="crumb" { a href="/" { "La relève" } " / " (name(&u.key)) }
        div class="title" { h1 { (name(&u.key)) " " (version(&u)) } (pill(if u.scheduled() { "scheduled" } else { &u.status })) }
        @if busy { p class="lede" role="status" { "Sauvegarde en cours, la mise à jour suit. La page se rafraîchit toute seule." } }
        @else { (actions(&app, &u, previous)) }
        @if let Some(code) = &u.reason { p class="lede" { (reason(code)) } }
        @if let Some(error) = u.last_error.as_ref().filter(|_| !busy) {
            p class="alert" role="alert" { "La dernière tentative n’a pas abouti : " (reason(error)) "." }
        }
        div class="stack" {
            div class="cols" {
                div class="column" {
                    (changes(&app, &u))
                    (breaking(&u))
                }
                (facts(&u))
            }
            @if u.status != "done" && u.applied() { (checkpoint_table(&app, &u, &offsets, &done)) }
            (proof(&u))
        }
    };
    let needs = needs_attention(&app.store.since(now() - 3 * 86400)?, now()).len();
    Ok(layout(&app, "/", name(&u.key), needs, content).into_response())
}

/// The buttons that fit the state of the update.
fn actions(app: &App, u: &Update, previous: bool) -> Markup {
    let stale = app.config.backup_command.is_some()
        && update::stateful(app, &u.key)
        && !update::backup_fresh(app, &u.key);
    html! {
        @if u.status == "pending" {
            div class="btns actions" {
                @if stale { (button(u.id, "backup", "Sauvegarder puis appliquer", true)) }
                @else { (button(u.id, "apply", "Appliquer cette version", true)) }
                (button(u.id, "hold", "Garder en attente", false))
            }
        }
        @if u.status == "held" {
            div class="btns actions" { (button(u.id, "release", "Reproposer", false)) }
        }
        @if previous && matches!(u.status.as_str(), "watching" | "failed" | "ok" | "untested") {
            div class="btns actions" { (button(u.id, "rollback", "Revenir à la version précédente", false)) }
        }
    }
}

fn changes(app: &App, u: &Update) -> Markup {
    let link = u.notes_url.as_deref().filter(|l| l.starts_with("https://"));
    html! {
                    section class="card" {
                        header {
                            h2 { "Ce qui change" }
                            @if u.notes_kind.as_deref() == Some("releases") { span { "Toutes les versions traversées" } }
                            span { @if u.summary.is_some() && u.notes_kind.as_deref() != Some("rebuild") { "Résumé écrit par l’IA" } }
                        }
                        @if let Some(summary) = &u.summary {
                            p { (summary) }
                            @if let Some(risk) = &u.risk { p class="note" { "Risque estimé : " (word(risk)) } }
                        } @else if u.notes_kind.as_deref() == Some("none") {
                            div class="empty" { b { "Image changée, aucune note trouvée" } "Déclare la source des notes pour ce service." }
                        } @else if let Some(error) = &u.brain_error {
                            div class="empty" { b { "Résumé indisponible" } (error) }
                        } @else if app.brain.backend == Backend::None && u.notes_url.is_some() {
                            p { "Aucun résumeur configuré." }
                        } @else {
                            p class="note" { "Recherche des notes en cours." }
                        }
                        @if let Some(link) = link {
                            p class="more" {
                                a href=(link) rel="noreferrer" {
                                    @if u.notes_kind.as_deref() == Some("commits") { "Voir les commits" } @else { "Lire les notes de version" }
                                }
                            }
                        }
                    }
    }
}

fn breaking(u: &Update) -> Markup {
    html! {
                    @if !u.breaking.is_empty() {
                        section class="card" {
                            header { h2 { "Ce qui peut casser" } span { "Citations exactes des notes" } }
                            @for quote in &u.breaking { blockquote { "“" (plain(quote)) "”" } }
                        }
                    }
    }
}

fn facts(u: &Update) -> Markup {
    let short = |image: &str| image.trim_start_matches("sha256:").chars().take(12).collect::<String>();
    html! {
                section class="card" {
                    header { h2 { "Les faits" } }
                    dl class="kv" {
                        div { dt { "Image" } dd class="mono" { (&u.image_ref) } }
                        div { dt { "Avant" } dd class="mono" { (short(&u.from_image)) } }
                        div { dt { "Après" } dd class="mono" { (short(&u.to_image)) } }
                        @if u.applied() { div { dt { "Appliquée" } dd { (when(u.applied_at)) } } }
                        div { dt { "Vue par Dozy" } dd { (when(u.detected_at)) } }
                    }
                }
    }
}

fn checkpoint_table(app: &App, u: &Update, offsets: &[i64], done: &[Checkpoint]) -> Markup {
    html! {
            section class="card" {
                header { h2 { "Points de contrôle" } }
                table {
                    thead { tr { th { "Moment" } th { "Résultat" } th { "Redémarrages" } th { "Santé" } } }
                    tbody {
                        @for (position, offset) in offsets.iter().enumerate() {
                            @let found = done.iter().find(|c| c.position == position as i64);
                            tr {
                                td { b { (&app.config.checkpoints[position]) } span class="sub" { (when(found.map_or(u.applied_at + offset, |c| c.at))) } }
                                td {
                                    @match found.map(|c| c.result.as_str()) {
                                        Some("passed") => span class="pill pos" { "Réussi" },
                                        Some("nothing_wrong") => span class="pill" { "Rien d’anormal" },
                                        Some("stopped") => span class="pill" { "Arrêté" },
                                        Some("unmeasured") => span class="note" { "Non mesuré" },
                                        Some("failed") => span class="pill neg" { "Échec" },
                                        _ => span class="note" { @if u.status == "watching" { "À venir" } @else { "Non mesuré" } },
                                    }
                                }
                                td data-l="Redémarrages" { @match found.and_then(|c| c.restarts) { Some(n) => (n), None => "—" } }
                                td data-l="Santé" {
                                    @match found.and_then(|c| c.health.as_deref()) { Some("") => "aucun healthcheck", Some(h) => (word(h)), None => "—" }
                                }
                            }
                        }
                    }
                }
            }
    }
}

/// The last log lines around a failure.
fn proof(u: &Update) -> Markup {
    html! {
            @if let Some(log) = u.log_excerpt.as_deref().filter(|l| !l.is_empty()) {
                section class="card" {
                    header { h2 { "La preuve" } span { "Dernières lignes du journal, gardées sur cette machine" } }
                    pre { (log) }
                }
            }
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Action {
    csrf: String,
}

pub(super) async fn act(
    State(app): State<Arc<App>>,
    Path((id, action)): Path<(i64, String)>,
    Form(form): Form<Action>,
) -> Result<Response, Failure> {
    if form.csrf != csrf() {
        return Ok((StatusCode::FORBIDDEN, "Recharge la page puis recommence.").into_response());
    }
    match action.as_str() {
        "hold" => update::set_held(&app, id, true)?,
        "release" => update::set_held(&app, id, false)?,
        "backup" => update::back_up_and_apply(app, id),
        // Slow: the page shows the progress instead of waiting. What can be refused is checked first.
        "apply" | "rollback" => {
            if action == "apply"
                && let Err(e) = update::preflight(&app, id).await
            {
                app.store.set_error(id, &format!("{e:#}"))?;
                return Ok(Redirect::to(&format!("/update/{id}")).into_response());
            }
            tokio::spawn(async move {
                let result = if action == "apply" {
                    update::apply(&app, id).await
                } else {
                    update::rollback(&app, id, "asked by the owner").await
                };
                if let Err(e) = result {
                    eprintln!("{action} {id}: {e:#}");
                }
            });
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
    }
    Ok(Redirect::to(&format!("/update/{id}")).into_response())
}
