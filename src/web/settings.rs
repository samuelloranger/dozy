//! The global settings and the summarizer, plus what saving a form involves.

use super::assets::head_links;
use super::layout::{Failure, Page, layout, when};
use super::queries::needs;
use super::security::{refused, token};
use super::widgets::{LANES, input, lane_code, select};
use crate::config::{self, Backend, Brain};
use crate::{App, brain};
use axum::Form;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use maud::html;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) type Fields = Form<HashMap<String, String>>;

pub(super) fn field<'a>(form: &'a HashMap<String, String>, name: &str) -> &'a str {
    form.get(name).map_or("", |v| v.trim())
}

/// Settings are read at start: finish what is in progress, exit, and let systemd start again.
pub(super) fn saved(app: &Arc<App>, back: &str, note: &str) -> Response {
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
                (head_links())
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

pub(super) fn invalid(back: &str, error: &str) -> Response {
    let page = html! {
        (maud::DOCTYPE)
        html lang="fr" {
            head { meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1"; (head_links()) }
            body { main class="sheet" { h1 { "Non enregistré" } p class="lede" { (error) } p class="more" { a class="btn" href=(back) { "Corriger" } } } }
        }
    };
    (StatusCode::UNPROCESSABLE_ENTITY, page).into_response()
}

pub(super) fn table(pairs: Vec<(&str, toml::Value)>) -> toml::Table {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub(super) async fn settings(State(app): State<Arc<App>>) -> Page {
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

pub(super) async fn save_updates(State(app): State<Arc<App>>, Form(form): Fields) -> Response {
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

pub(super) async fn save_brain(State(app): State<Arc<App>>, Form(form): Fields) -> Result<Response, Failure> {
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

pub(super) async fn test_brain(State(app): State<Arc<App>>, Form(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&form) {
        return Ok(no);
    }
    let request = brain::Request { service: "exemple", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
    let _one = app.summarizing.lock().await;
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
