//! The morning report: what needs a decision, what happened overnight, what Dozy cannot judge.

use super::layout::{Page, layout, pill, when};
use super::night::night;
use super::queries::{current_updates, has_proof, is_blind, lacks_notes, needs_attention};
use super::security::csrf;
use super::widgets::{deploy_table, update_table};
use crate::notify::{name, reason, version};
use crate::store::{Deploy, Known, Update};
use crate::{App, now};
use axum::extract::State;
use maud::{Html as Markup, html};
use std::sync::Arc;

pub(super) async fn home(State(app): State<Arc<App>>) -> Page {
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
    let checking = app.running.try_lock().is_err();
    let checked_at = app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok());
    let check_report = app.store.meta("check_report")?;
    let content = html! {
        @if checking { meta http-equiv="refresh" content="6"; }
        (title_bar(&attention, failed_deploys, checking))
        @if let (Some(when_checked), Some(report)) = (checked_at.filter(|t| at - t < 3600), &check_report) {
            p class="note" { "Vérifié à " (when(when_checked)) " : " (report) }
        }
        p class="lede" {
            @if recent.is_empty() { "Aucune mise à jour vue depuis 24 h." }
            @else { (recent.len()) " mise(s) à jour depuis 24 h." }
        }
        div class="stack" {
            (attention_card(&attention))
            (on_the_way(&deploys, &updates))
            (kpis(&recent))
            div class="cols" {
                (night(&updates, &app.config.checkpoint_seconds()?, at))
                (blind_card(&app, &blind))
            }
            (verdicts_card(&verdicts))
        }
    };
    Ok(layout(&app, "/", "La relève", attention.len(), content))
}

fn title_bar(attention: &[&Update], failed_deploys: usize, checking: bool) -> Markup {
    html! {
        div class="title" {
            h1 { "La relève de ce matin" }
            @if attention.is_empty() && failed_deploys == 0 { span class="pill pos" { "Rien à régler" } }
            @else { span class="pill warn" { (attention.len() + failed_deploys) " à regarder" } }
            span class="grow" {}
            form method="post" action="/check" {
                input type="hidden" name="csrf" value=(csrf());
                button class="btn" type="submit" disabled[checking] { @if checking { "Vérification en cours…" } @else { "Vérifier maintenant" } }
            }
        }
    }
}

fn attention_card(attention: &[&Update]) -> Markup {
    html! {
            @if !attention.is_empty() {
                section class="card" {
                    header { h2 { "À regarder" } }
                    @for u in attention {
                        article class="need" {
                            div {
                                (pill(&u.status))
                                h3 { (name(&u.key)) " " (version(u)) }
                                p { (reason(u.reason.as_deref().unwrap_or(""))) }
                            }
                            div class="btns" { a class="btn" href=(format!("/update/{}", u.id)) { @if u.status == "pending" { "Voir et décider" } @else { "Voir la preuve" } } }
                        }
                    }
                }
            }
    }
}

/// Deployments, and the updates the next run will apply.
fn on_the_way(deploys: &[Deploy], updates: &[Update]) -> Markup {
    html! {
            @if !deploys.is_empty() {
                section class="card" {
                    header { h2 { "Déploiements" } span { "3 derniers jours" } }
                    (deploy_table(deploys))
                }
            }
            @if updates.iter().any(|u| u.scheduled()) {
                section class="card" {
                    header { h2 { "Prévues à la prochaine passe" } span { "Elles s’appliqueront toutes seules" } }
                    (update_table(&updates.iter().filter(|u| u.scheduled()).collect::<Vec<_>>()))
                }
            }
    }
}

fn kpis(recent: &[Update]) -> Markup {
    let count = |status: &str| recent.iter().filter(|u| u.status == status).count();
    html! {
            dl class="kpis" {
                div { dt { "Vues" } dd { (recent.len()) } small { "depuis 24 h" } }
                div { dt { "Saines" } dd { (count("ok")) } small { "et " (count("untested")) " non testée(s)" } }
                div { dt { "En surveillance" } dd { (count("watching")) } small { "verdict à venir" } }
                div class=[(count("failed") + count("rolled_back") > 0).then_some("bad")] {
                    dt { "Échecs" } dd { (count("failed") + count("rolled_back")) }
                    small { (count("rolled_back")) " revenu(s) en arrière" }
                }
            }
    }
}

fn blind_card(app: &App, blind: &[&Known]) -> Markup {
    html! {
                section class="card" {
                    header { h2 { "Angles morts" } span { "Ce qui empêche de juger, revu chaque jour" } }
                    @if blind.is_empty() { p { "Aucun : chaque service a une preuve de santé, et des notes quand il y en a." } }
                    dl class="kv" {
                        @for s in blind.iter().take(6) {
                            div {
                                dt { (name(&s.key)) }
                                dd {
                                    span class="pill warn" {
                                        @match (has_proof(app, s), !lacks_notes(app, s)) {
                                            (false, false) => "Ni sonde ni notes",
                                            (false, true) => "Aucune sonde",
                                            _ => "Aucunes notes trouvées",
                                        }
                                    }
                                }
                            }
                        }
                    }
                    @if !blind.is_empty() {
                        p class="more" { a class="btn" href="/services?tab=blind" { "Voir les " (blind.len()) } }
                    }
                }
    }
}

fn verdicts_card(verdicts: &[&Update]) -> Markup {
    html! {
            section class="card" {
                header { h2 { "Verdicts de ce matin" } span { "Fenêtres terminées depuis 24 h" } }
                @if verdicts.is_empty() {
                    div class="empty" { b { "Aucun verdict encore" } "Le premier tombe à la fin de la fenêtre de surveillance." }
                } @else {
                    (update_table(verdicts))
                }
            }
    }
}
