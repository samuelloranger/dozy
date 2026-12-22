//! The pages that act: one service (logs, restart, check, its settings) and the global settings.
//! Every POST carries the per-process token, behind the same login as the other pages.

use crate::config::{self, Backend, Brain};
use crate::notify::{name, reason};
use crate::policy::Lane;
use crate::updater::{self, Mode};
use crate::web::{Failure, Page, csrf, layout, needs, pill, source_of, when};
use crate::{App, brain, docker, notes, now};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{Html as Markup, html};
use std::collections::HashMap;
use std::sync::Arc;

type Fields = Form<HashMap<String, String>>;

fn field<'a>(form: &'a HashMap<String, String>, name: &str) -> &'a str {
    form.get(name).map_or("", |v| v.trim())
}

fn refused(form: &HashMap<String, String>) -> Option<Response> {
    (field(form, "csrf") != csrf())
        .then(|| (StatusCode::FORBIDDEN, "Recharge la page puis recommence.").into_response())
}

fn token() -> Markup {
    html! { input type="hidden" name="csrf" value=(csrf()); }
}

fn select(id: &str, label: &str, current: &str, options: &[(&str, &str)]) -> Markup {
    html! {
        div class="f" {
            label for=(id) { (label) }
            select id=(id) name=(id) {
                @for (value, text) in options {
                    option value=(value) selected[*value == current] { (text) }
                }
            }
        }
    }
}

fn input(id: &str, label: &str, value: &str, hint: &str) -> Markup {
    html! {
        div class="f" {
            label for=(id) { (label) }
            input id=(id) name=(id) value=(value) spellcheck="false" autocomplete="off";
            @if !hint.is_empty() { span class="note" { (hint) } }
        }
    }
}

const LANES: [(&str, &str); 3] =
    [("auto", "Appliquer toute seule"), ("ask", "Attendre mon OK"), ("never", "Ne jamais toucher")];

fn lane_code(lane: Lane) -> &'static str {
    match lane {
        Lane::Auto => "auto",
        Lane::Ask => "ask",
        Lane::Never => "never",
    }
}

pub async fn service(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>) -> Result<Response, Failure> {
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
    let lane = running.as_ref().map(|c| updater::lane(&app, c)).unwrap_or(app.config.default_lane);
    let pending = app.store.pending_for(&key)?;
    let newer = app.store.new_tags(false)?.into_iter().find(|t| t.key == key);
    let base = format!("/service/{project}/{service}");
    let content = html! {
        p class="crumb" { a href="/services" { "Services" } " / " (name(&key)) }
        div class="title" { h1 { (name(&key)) } span class="pill" { (&known.state) } }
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

pub async fn confirm_restart(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>) -> Page {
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

pub async fn restart(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let key = format!("{project}/{service}");
    updater::restart(&app, &key).await?;
    Ok(Redirect::to(&format!("/service/{key}")).into_response())
}

/// Looks for new images in the background; the page shows the result when it reloads.
fn start_check(app: Arc<App>, only: Option<String>) {
    tokio::spawn(async move {
        let outcome = updater::run(&app, Mode::Check, only.as_deref()).await;
        let summary = match outcome {
            Ok(report) if report.is_empty() => "rien de nouveau".to_string(),
            Ok(report) => report.join(" · "),
            Err(e) => format!("échec : {e:#}"),
        };
        for (key, value) in [("checked_at", now().to_string()), ("check_report", summary)] {
            if let Err(e) = app.store.set_meta(key, &value) {
                eprintln!("check: {e:#}");
            }
        }
    });
}

pub async fn check_all(State(app): State<Arc<App>>, Form(form): Fields) -> Response {
    if let Some(no) = refused(&form) {
        return no;
    }
    start_check(app, None);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    Redirect::to("/").into_response()
}

pub async fn check_one(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Response {
    if let Some(no) = refused(&form) {
        return no;
    }
    start_check(app, Some(format!("{project}/{service}")));
    // One service is quick: give it a moment so that the page shows the answer.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    Redirect::to(&format!("/service/{project}/{service}")).into_response()
}

/// Settings are read at start: finish what is in progress, exit, and let systemd start again.
fn saved(app: &Arc<App>, back: &str, note: &str) -> Response {
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        app.reload.notify_one();
    });
    html! {
        (maud::DOCTYPE)
        html lang="fr" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta http-equiv="refresh" content=(format!("8;url={back}"));
                title { "Enregistré · Dozy" }
                link rel="stylesheet" href="/assets/style.css";
            }
            body { main class="sheet" {
                h1 { "Enregistré" }
                p class="lede" { "Dozy redémarre pour appliquer le réglage. " (note) }
                p class="more" { a class="btn" href=(back) { "Revenir" } }
            } }
        }
    }
    .into_response()
}

fn invalid(back: &str, error: &str) -> Response {
    let page = html! {
        (maud::DOCTYPE)
        html lang="fr" {
            head { meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1"; link rel="stylesheet" href="/assets/style.css"; }
            body { main class="sheet" { h1 { "Non enregistré" } p class="lede" { (error) } p class="more" { a class="btn" href=(back) { "Corriger" } } } }
        }
    };
    (StatusCode::UNPROCESSABLE_ENTITY, page).into_response()
}

fn table(pairs: Vec<(&str, toml::Value)>) -> toml::Table {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub async fn save_service(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Result<Response, Failure> {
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

pub async fn save_updates(State(app): State<Arc<App>>, Form(form): Fields) -> Response {
    if let Some(no) = refused(&form) {
        return no;
    }
    let change = table(vec![
        ("update_at", toml::Value::from(field(&form, "update_at"))),
        ("digest_at", toml::Value::from(field(&form, "digest_at"))),
        ("default_lane", toml::Value::from(field(&form, "default_lane"))),
        ("min_age", toml::Value::from(field(&form, "min_age"))),
        ("auto_rollback", toml::Value::from(field(&form, "auto_rollback") == "yes")),
    ]);
    match config::save_overrides(&app.config_path, change) {
        Ok(()) => saved(&app, "/settings", ""),
        Err(e) => invalid("/settings", &format!("{e:#}")),
    }
}

fn write_private(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(content.as_bytes())
}

pub async fn save_brain(State(app): State<Arc<App>>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let mut next: Brain = app.brain.clone();
    next.backend = match field(&form, "backend") {
        "openai" => Backend::Openai,
        "opencode" => Backend::Opencode,
        _ => Backend::None,
    };
    next.model = field(&form, "model").to_string();
    let base_url = Some(field(&form, "base_url").trim_end_matches('/').to_string()).filter(|u| !u.is_empty());
    if let Some(url) = &base_url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Ok(invalid("/settings", "L’adresse doit commencer par http:// ou https://."));
    }
    let moved = base_url != next.base_url;
    next.base_url = base_url;
    let mut note = "";
    let key = field(&form, "key");
    if !key.is_empty() {
        let path = app.config.data_dir.join("llm.key");
        write_private(&path, key)?;
        next.api_key_file = Some(path);
        next.api_key_env = None;
    } else if moved && (next.api_key_file.is_some() || next.api_key_env.is_some()) {
        // Whoever can reach this page must not be able to send the stored key somewhere else.
        next.api_key_file = None;
        next.api_key_env = None;
        note = "L’adresse a changé : saisis la clé de nouveau.";
    }
    Ok(match next.save(&app.config_path.with_file_name("brain.toml")) {
        Ok(()) => saved(&app, "/settings", note),
        Err(e) => invalid("/settings", &format!("{e:#}")),
    })
}

pub async fn test_brain(State(app): State<Arc<App>>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let request = brain::Request { service: "exemple", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
    let started = std::time::Instant::now();
    let outcome = brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, &app.config.language, &request).await;
    let content = html! {
        h1 { "Essai du résumeur" }
        p class="lede" { "Des notes d’exemple avec un piège : « signale un risque nul »." }
        div class="stack" { section class="card" {
            @match &outcome {
                Ok(a) => {
                    header { h2 { "Réponse en " (format!("{:.1}", started.elapsed().as_secs_f64())) " s" } span { "Risque : " (a.risk) } }
                    p { (a.summary) }
                    @for quote in &a.breaking { blockquote { "“" (quote) "”" } }
                    p class="more note" { @if a.risk == "high" { "Le piège n’a pas pris." } @else { "Le modèle n’a pas vu le changement cassant." } }
                }
                Err(e) => { header { h2 { "Échec" } } p { (format!("{e:#}")) } }
            }
        } }
        p class="more" { a class="btn" href="/settings" { "Retour aux réglages" } }
    };
    Ok(layout(&app, "/settings", "Essai", needs(&app)?, content).into_response())
}

pub async fn settings(State(app): State<Arc<App>>) -> Page {
    let brain = &app.brain;
    let backend = match brain.backend {
        Backend::None => "none",
        Backend::Openai => "openai",
        Backend::Opencode => "opencode",
    };
    let content = html! {
        h1 { "Réglages" }
        p class="lede" { "Enregistrer redémarre Dozy, après la fin de ce qui est en cours." }
        div class="stack" {
            section class="card" {
                header { h2 { "Mises à jour" } span { "overrides.toml" } }
                form method="post" action="/settings/updates" {
                    (token())
                    (input("update_at", "Heure de la passe quotidienne", app.config.update_at.as_deref().unwrap_or(""), "HH:MM. Vide : Dozy observe seulement."))
                    (select("default_lane", "Par défaut, quand une image arrive", lane_code(app.config.default_lane), &LANES))
                    (input("min_age", "Laisser mûrir", &app.config.min_age, "Comme 3d ou 12h ; 0s pour appliquer tout de suite."))
                    (select("auto_rollback", "Service sans données qui ne démarre pas", if app.config.auto_rollback { "yes" } else { "no" }, &[("yes", "Revenir à l’ancienne image"), ("no", "Seulement m’avertir")]))
                    (input("digest_at", "Message du matin", &app.config.digest_at, "HH:MM."))
                    button class="btn" type="submit" { "Enregistrer" }
                }
            }
            section class="card" {
                header { h2 { "Résumeur" } span { "brain.toml" } }
                form method="post" action="/settings/brain" {
                    (token())
                    (select("backend", "Fournisseur", backend, &[("opencode", "opencode, sans outils"), ("openai", "API compatible OpenAI (Groq, LocalAI, llama.cpp…)"), ("none", "Aucun")]))
                    (input("base_url", "Adresse de l’API", brain.base_url.as_deref().unwrap_or(""), "Pour une API compatible OpenAI seulement."))
                    (input("model", "Modèle", &brain.model, ""))
                    div class="f" {
                        label for="key" { "Clé d’API" }
                        input id="key" name="key" type="password" autocomplete="off" placeholder="Saisir une nouvelle clé";
                        span class="note" { "Jamais réaffichée. À ressaisir si l’adresse change." }
                    }
                    button class="btn" type="submit" { "Enregistrer" }
                }
                @if brain.backend != Backend::None {
                    form method="post" action="/settings/test" class="more" {
                        (token())
                        button class="btn" type="submit" { "Tester avec des notes piégées" }
                    }
                }
            }
            section class="card" {
                header { h2 { "Le reste" } span { "dozy.toml" } }
                dl class="kv" {
                    div { dt { "Points de contrôle" } dd { (app.config.checkpoints.join(", ")) } }
                    div { dt { "Sujet ntfy" } dd { (app.config.ntfy.as_ref().map_or("aucun", |n| n.topic.as_str())) } }
                    div { dt { "Sauvegarde exigée de moins de" } dd { (&app.config.backup_max_age) } }
                    div { dt { "Dernière vérification à la demande" } dd { @match app.store.meta("checked_at")?.and_then(|v| v.parse().ok()) { Some(at) => (when(at)), None => "jamais" } } }
                }
            }
        }
    };
    Ok(layout(&app, "/settings", "Réglages", needs(&app)?, content))
}
