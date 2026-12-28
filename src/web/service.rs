//! One service: its journal, its restart button and its own settings.

use super::layout::{Failure, Page, layout, pill, word};
use super::queries::{needs, source_of};
use super::security::{refused, token};
use super::settings::{Fields, field, invalid, saved, table};
use super::widgets::{LANES, input, lane_code, select};
use crate::notify::{name, reason};
use crate::{App, config, docker, notes, update};
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use maud::html;
use std::sync::Arc;

pub(super) async fn service(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>) -> Result<Response, Failure> {
    let key = format!("{project}/{service}");
    let Some(known) = app.store.known()?.into_iter().find(|k| k.key == key) else {
        return Ok((StatusCode::NOT_FOUND, "Service inconnu.").into_response());
    };
    let running = docker::containers(&app.config.stacks_dir).await?.into_iter().find(|c| c.key() == key);
    let logs = match &running {
        Some(c) => docker::logs(&c.id, 200).await.unwrap_or_else(|e| format!("{e:#}")),
        None => String::new(),
    };
    let settings = app.config.services.get(&key);
    let lane = running.as_ref().map(|c| update::lane(&app, c)).unwrap_or(app.config.default_lane);
    let pending = app.store.pending_for(&key)?;
    let newer = app.store.new_tags(false)?.into_iter().find(|t| t.key == key);
    let base = format!("/service/{project}/{service}");
    let content = html! {
        p class="crumb" { a href="/services" { "Services" } " / " (name(&key)) }
        div class="title" { h1 { (name(&key)) } span class="pill" { (word(&known.state)) } }
        p class="lede mono" { (&known.image_ref) }
        div class="btns actions" {
            form method="post" action=(format!("{base}/check")) { (token()) button class="btn primary" type="submit" { "Vérifier ce service" } }
            a class="btn" href=(format!("{base}/restart")) { "Redémarrer" }
        }
        div class="stack" {
            @if let Some(u) = &pending {
                section class="card" {
                    header { h2 { "Une mise à jour attend" } (pill("pending")) }
                    p { (reason(u.reason.as_deref().unwrap_or("approval required"))) }
                    p class="more" { a class="btn" href=(format!("/update/{}", u.id)) { "Voir et appliquer" } }
                }
            }
            @if let Some(tag) = &newer {
                section class="card" {
                    header { h2 { "Nouvelle version" } span { "Fixée dans le compose" } }
                    p { span class="mono" { (&tag.current) } " → " span class="mono" { (&tag.latest) } ". Change le tag dans le fichier compose pour la prendre." }
                    @if crate::policy::major_bump(Some(&tag.current), Some(&tag.latest)) {
                        p class="alert" { "Version majeure : lis les notes avant. Une base de données ne change pas de version majeure en changeant seulement le tag." }
                    }
                }
            }
            section class="card" {
                header { h2 { "Réglages de ce service" } span { "Enregistrés dans overrides.toml" } }
                form method="post" action=(format!("{base}/settings")) {
                    (token())
                    (select("lane", "Quand une image arrive", lane_code(lane), &LANES))
                    (input("probe", "Sonde HTTP", settings.and_then(|s| s.probe.as_deref()).unwrap_or(""), "Adresse qui doit répondre pendant la surveillance. Vide : aucune."))
                    (input("notes", "Source des notes", &source_of(&app, &known).unwrap_or_default(), "owner/repo sur GitHub."))
                    (input("min_age", "Laisser mûrir", settings.and_then(|s| s.min_age.as_deref()).unwrap_or(""), "Comme 3d ou 12h. Vide : le réglage général."))
                    button class="btn" type="submit" { "Enregistrer" }
                }
            }
            section class="card" {
                header { h2 { "Journal" } span { "200 dernières lignes" } }
                @if logs.is_empty() { p class="note" { "Rien à montrer." } } @else { pre class="logs" { (logs) } }
            }
        }
    };
    Ok(layout(&app, "/services", name(&key), needs(&app)?, content).into_response())
}

pub(super) async fn confirm_restart(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>) -> Page {
    let key = format!("{project}/{service}");
    let base = format!("/service/{project}/{service}");
    let content = html! {
        h1 { "Redémarrer " (name(&key)) " ?" }
        p class="lede" { "Le service sera coupé quelques secondes. S’il porte le réseau d’autres conteneurs, ils redémarrent aussi." }
        div class="btns actions" {
            form method="post" action=(format!("{base}/restart")) { (token()) button class="btn primary" type="submit" { "Redémarrer" } }
            a class="btn" href=(base) { "Annuler" }
        }
    };
    Ok(layout(&app, "/services", "Redémarrer", needs(&app)?, content))
}

pub(super) async fn restart(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    update::restart(&app, &key).await?;
    Ok(Redirect::to(&format!("/service/{key}")).into_response())
}

pub(super) async fn save_service(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    let back = format!("/service/{key}");
    if !app.store.known()?.iter().any(|k| k.key == key) {
        return Ok((StatusCode::NOT_FOUND, "Service inconnu.").into_response());
    }
    let notes_value = field(&form, "notes");
    let notes_setting = if notes_value.is_empty() {
        String::new()
    } else {
        match notes::repo_slug(&format!("github:{}", notes_value.trim_start_matches("github:"))) {
            Some(slug) => format!("github:{slug}"),
            None => return Ok(invalid(&back, "La source des notes s’écrit owner/repo.")),
        }
    };
    let mut values = vec![
        ("lane", toml::Value::from(field(&form, "lane"))),
        ("probe", toml::Value::from(field(&form, "probe"))),
        ("notes", toml::Value::from(notes_setting)),
    ];
    if !field(&form, "min_age").is_empty() {
        values.push(("min_age", toml::Value::from(field(&form, "min_age"))));
    }
    let services = table(vec![(key.as_str(), toml::Value::Table(table(values)))]);
    let change = table(vec![("services", toml::Value::Table(services))]);
    Ok(match config::save_overrides(&app.config_path, change) {
        Ok(()) => saved(&app, &back, ""),
        Err(e) => invalid(&back, &format!("{e:#}")),
    })
}
