//! The read-only page. Rendered on the server, no JavaScript; maud escapes every value.

use crate::config::Backend;
use crate::notify::{name, reason, version};
use crate::store::{Deploy, Known, Update};
use crate::{App, manage, notes, now, updater};
use anyhow::Result;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Router, routing::{get, post}};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::OnceLock;
use chrono::{Local, TimeZone};
use maud::{DOCTYPE, Html as Markup, html};
use std::collections::HashMap;
use std::sync::Arc;

const STYLE: &str = include_str!("../assets/style.css");
const OWL: &str = include_str!("../assets/owl.svg");
const FONTS: [(&str, &[u8]); 3] = [
    ("plex-400.woff2", include_bytes!("../assets/fonts/plex-400.woff2")),
    ("plex-500.woff2", include_bytes!("../assets/fonts/plex-500.woff2")),
    ("plex-600.woff2", include_bytes!("../assets/fonts/plex-600.woff2")),
];

pub fn router(app: Arc<App>) -> Router {
    let pages = Router::new()
        .route("/", get(home))
        .route("/updates", get(history))
        .route("/update/{id}", get(detail))
        .route("/update/{id}/{action}", post(act))
        .route("/check", post(manage::check_all))
        .route("/services", get(services))
        .route("/service/{project}/{service}", get(manage::service))
        .route("/service/{project}/{service}/check", post(manage::check_one))
        .route("/service/{project}/{service}/restart", get(manage::confirm_restart).post(manage::restart))
        .route("/service/{project}/{service}/settings", post(manage::save_service))
        .route("/settings", get(manage::settings))
        .route("/settings/updates", post(manage::save_updates))
        .route("/settings/brain", post(manage::save_brain))
        .route("/settings/test", post(manage::test_brain))
        .route("/assets/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], STYLE) }))
        .route("/assets/owl.svg", get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], OWL) }))
        .route("/assets/{font}", get(font))
        .layer(middleware::from_fn_with_state(app.clone(), require_login));
    Router::new()
        .route("/healthz", get(health))
        // No login: the token is the credential, as it was for the tool Dozy replaces.
        .route("/api/webhooks/trigger/{token}", post(webhook))
        .merge(pages)
        .layer(middleware::from_fn(security_headers))
        .with_state(app)
}

pub async fn serve(app: Arc<App>) -> Result<()> {
    let address = app.config.listen.clone();
    let mut warned = false;
    // The address can belong to a bridge that only exists once Docker is up.
    let listener = loop {
        match tokio::net::TcpListener::bind(&address).await {
            Ok(listener) => break listener,
            Err(e) => {
                if !warned {
                    eprintln!("waiting for {address}: {e}");
                    warned = true;
                }
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
        }
    };
    eprintln!("listening on {address}");
    axum::serve(listener, router(app)).await?;
    Ok(())
}

async fn require_login(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if let Some(name) = &app.config.auth_header
        && request.headers().get(name.as_str()).is_none_or(|v| v.is_empty())
    {
        return (StatusCode::UNAUTHORIZED, "Log in through the reverse proxy.").into_response();
    }
    next.run(request).await
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self'; font-src 'self'; \
             base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => ([(header::CONTENT_TYPE, "font/woff2")], *bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Random per process: a form from another site cannot know it.
pub(crate) fn csrf() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let mut bytes = [0u8; 24];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .expect("reading /dev/urandom");
        hex(&bytes)
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn webhook(State(app): State<Arc<App>>, Path(token): Path<String>) -> Response {
    let digest = hex(&Sha256::digest(token.as_bytes()));
    let Some(hook) = app.config.webhooks.iter().find(|w| w.token_sha256.eq_ignore_ascii_case(&digest)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let name = hook.name.clone();
    tokio::spawn(async move {
        let outcome = updater::deploy(&app, &name).await;
        eprintln!("deploy {name}: {outcome:?}");
        if let Err(e) = crate::notify::deployed(&app, &name, &outcome).await {
            eprintln!("notification failed: {e:#}");
        }
    });
    (StatusCode::ACCEPTED, "accepted").into_response()
}

#[derive(serde::Deserialize)]
struct Action {
    csrf: String,
}

async fn act(
    State(app): State<Arc<App>>,
    Path((id, action)): Path<(i64, String)>,
    Form(form): Form<Action>,
) -> Result<Response, Failure> {
    if form.csrf != csrf() {
        return Ok((StatusCode::FORBIDDEN, "Recharge la page puis recommence.").into_response());
    }
    match action.as_str() {
        "hold" => updater::set_held(&app, id, true)?,
        "release" => updater::set_held(&app, id, false)?,
        // Slow: the page shows the progress instead of waiting. What can be refused is checked first.
        "apply" | "rollback" => {
            if action == "apply"
                && let Err(e) = updater::preflight(&app, id).await
            {
                app.store.set_error(id, &format!("{e:#}"))?;
                return Ok(Redirect::to(&format!("/update/{id}")).into_response());
            }
            tokio::spawn(async move {
                let result = if action == "apply" {
                    updater::apply(&app, id).await
                } else {
                    updater::rollback(&app, id, "asked by the owner").await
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

fn button(id: i64, action: &str, label: &str, primary: bool) -> Markup {
    html! {
        form method="post" action=(format!("/update/{id}/{action}")) {
            input type="hidden" name="csrf" value=(csrf());
            button class=(if primary { "btn primary" } else { "btn" }) type="submit" { (label) }
        }
    }
}

/// Not healthy when the observer has stopped looking: what an outside monitor should ask.
async fn health(State(app): State<Arc<App>>) -> Response {
    let interval = crate::config::duration(&app.config.interval).map_or(30, |d| d.as_secs() as i64);
    // A long recreation holds the observer back: leave room for it.
    let limit = (interval * 10).max(900);
    match app.store.meta("last_event_at").ok().flatten().and_then(|v| v.parse::<i64>().ok()) {
        Some(at) if now() - at > limit => {
            (StatusCode::SERVICE_UNAVAILABLE, format!("no cycle for {} s", now() - at)).into_response()
        }
        _ => "ok".into_response(),
    }
}

pub(crate) struct Failure(anyhow::Error);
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
pub(crate) type Page = Result<Markup, Failure>;

/// The count shown next to the home link.
pub(crate) fn needs(app: &App) -> anyhow::Result<usize> {
    let at = now();
    let mut updates = app.store.since(at - 3 * 86400)?;
    for old in app.store.waiting()? {
        if !updates.iter().any(|u| u.id == old.id) {
            updates.push(old);
        }
    }
    Ok(needs_attention(&updates, at).len())
}

fn clock(at: i64) -> String {
    Local.timestamp_opt(at, 0).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

pub(crate) fn when(at: i64) -> String {
    let Some(time) = Local.timestamp_opt(at, 0).single() else { return String::new() };
    match (time.date_naive() - Local::now().date_naive()).num_days() {
        0 => time.format("%H:%M").to_string(),
        -1 => time.format("hier %H:%M").to_string(),
        1 => time.format("demain %H:%M").to_string(),
        _ => time.format("%Y-%m-%d %H:%M").to_string(),
    }
}

pub(crate) fn pill(status: &str) -> Markup {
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
    ("/updates", "Mises à jour", "Historique", "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"),
    ("/services", "Services", "Services", "M21 8 12 3 3 8v8l9 5 9-5zM3 8l9 5 9-5M12 13v8"),
    ("/settings", "Réglages", "Réglages", "M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0M14 4v4M8 10v4M16 16v4"),
];

pub(crate) fn layout(app: &App, active: &str, title: &str, needs: usize, content: Markup) -> Markup {
    let icon = |path: &str| html! { svg class="i" viewBox="0 0 24 24" aria-hidden="true" { path d=(path) {} } };
    let checked = app.store.meta("last_event_at").ok().flatten().and_then(|v| v.parse::<i64>().ok());
    html! {
        (DOCTYPE)
        html lang="fr" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) " · Dozy" }
                link rel="icon" href="/assets/owl.svg" type="image/svg+xml";
                link rel="stylesheet" href="/assets/style.css";
            }
            body {
                div class="frame" {
                    div class="brand" { img src="/assets/owl.svg" alt="" width="30" height="30"; "Dozy" }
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

fn needs_attention(updates: &[Update], at: i64) -> Vec<&Update> {
    // A failure stays in front until a newer update of the same service replaces it, at most 3 days.
    let mut latest: HashMap<&str, &Update> = HashMap::new();
    for u in updates {
        let entry = latest.entry(&u.key).or_insert(u);
        if u.id > entry.id {
            *entry = u;
        }
    }
    let mut failed: Vec<&Update> = latest
        .into_values()
        .filter(|u| {
            (u.status == "pending" && !u.scheduled())
                || (matches!(u.status.as_str(), "failed" | "rolled_back")
                    && at - u.decided_at.unwrap_or(u.applied_at) < 3 * 86400)
        })
        .collect();
    failed.sort_by_key(|u| -u.id);
    failed
}

/// Signature view: each update and its watch window on one shared time axis.
fn night(updates: &[Update], checkpoints: &[i64], at: i64) -> Markup {
    let (low, high) = (at - 26 * 3600, at + 22 * 3600);
    let x = |t: i64| (t.clamp(low, high) - low) as f64 / (high - low) as f64 * 100.0;
    let span = |a: i64, b: i64| format!("left:{:.2}%;width:{:.2}%", x(a), (x(b) - x(a)).max(0.6));
    let window = *checkpoints.last().unwrap_or(&86400);
    let mut rows: Vec<&Update> = updates.iter().filter(|u| u.happened() && u.applied_at + window > low).collect();
    rows.sort_by_key(|u| u.applied_at);
    let skip = rows.len().saturating_sub(12);
    html! {
        section class="card night" {
            header { h2 { "La nuit" } span { "Chaque mise à jour et sa fenêtre de surveillance" } }
            @if rows.is_empty() {
                div class="empty" { b { "Rien à montrer" } "Aucune mise à jour vue dans les dernières 24 h." }
            }
            @for u in rows.iter().skip(skip) {
                @let end = u.applied_at + window;
                @let until = u.decided_at.unwrap_or(at).min(end).min(at);
                @let label = format!("{} : appliquée {}", name(&u.key), when(u.applied_at));
                a class="row" href=(format!("/update/{}", u.id)) title=(label) {
                    span class="nm" { (name(&u.key)) }
                    span class="track" {
                        i class="bar" style=(span(u.applied_at, until)) {}
                        @if u.status == "watching" && end > at { i class="bar future" style=(span(at, end)) {} }
                        @for offset in checkpoints.iter().take(checkpoints.len().saturating_sub(1)) {
                            @if u.applied_at + offset <= until {
                                i class="tick" style=(format!("left:{:.2}%", x(u.applied_at + offset))) {}
                            }
                        }
                        @match u.status.as_str() {
                            "ok" => i class="end pos" style=(format!("left:{:.2}%", x(end))) {},
                            "untested" | "stopped" => i class="end neu" style=(format!("left:{:.2}%", x(end.min(at)))) {},
                            "failed" => i class="end neg" style=(format!("left:{:.2}%", x(until))) {},
                            "watching" => i class="end open" style=(format!("left:{:.2}%", x(end))) {},
                            _ => {}
                        }
                        i class="nowline" style=(format!("left:{:.2}%", x(at))) {}
                    }
                }
            }
            @if !rows.is_empty() {
                div class="axis" aria-hidden="true" {
                    span {}
                    span class="track" {
                        span style=(format!("left:{:.2}%", x(at - 18 * 3600))) { (clock(at - 18 * 3600)) }
                        span style=(format!("left:{:.2}%", x(at))) { "Maintenant" }
                        span style=(format!("left:{:.2}%", x(at + 16 * 3600))) { (clock(at + 16 * 3600)) }
                    }
                }
                div class="legend" {
                    span { b {} "Surveillé" } span { b class="f" {} "Reste à surveiller" } span { b class="d" {} "Saine" }
                    span { b class="n" {} "Non testée" } span { b class="x" {} "Échec" }
                }
            }
        }
    }
}

pub(crate) fn source_of(app: &App, service: &Known) -> Option<String> {
    let configured = app.config.services.get(&service.key).and_then(|s| s.notes.clone());
    configured.or_else(|| service.source.clone()).and_then(|s| notes::repo_slug(&s))
}

fn has_proof(app: &App, service: &Known) -> bool {
    !service.health.is_empty() || app.config.services.get(&service.key).is_some_and(|s| s.probe.is_some())
}

async fn home(State(app): State<Arc<App>>) -> Page {
    let at = now();
    let mut updates = app.store.since(at - 3 * 86400)?;
    for old in app.store.waiting()? {
        if !updates.iter().any(|u| u.id == old.id) {
            updates.push(old);
        }
    }
    let recent: Vec<Update> =
        updates.iter().filter(|u| u.happened() && (u.applied_at >= at - 86400 || u.status == "watching")).cloned().collect();
    let attention = needs_attention(&updates, at);
    let count = |status: &str| recent.iter().filter(|u| u.status == status).count();
    let verdicts: Vec<&Update> = updates
        .iter()
        .filter(|u| matches!(u.status.as_str(), "ok" | "untested") && u.decided_at.is_some_and(|d| d >= at - 86400))
        .collect();
    let known = app.store.known()?;
    let blind: Vec<&Known> = known.iter().filter(|s| !has_proof(&app, s) || source_of(&app, s).is_none()).collect();
    let deploys = app.store.deploys(at - 3 * 86400)?;
    let failed_deploys = deploys.iter().filter(|d| d.outcome.as_deref() == Some("failed")).count();
    let checking = app.running.try_lock().is_err();
    let checked_at = app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok());
    let check_report = app.store.meta("check_report")?;
    let content = html! {
        @if checking { meta http-equiv="refresh" content="6"; }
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
        @if let (Some(when_checked), Some(report)) = (checked_at.filter(|t| at - t < 3600), &check_report) {
            p class="note" { "Vérifié à " (when(when_checked)) " : " (report) }
        }
        p class="lede" {
            @if recent.is_empty() { "Aucune mise à jour vue depuis 24 h." }
            @else { (recent.len()) " mise(s) à jour depuis 24 h." }
        }
        div class="stack" {
            @if !attention.is_empty() {
                section class="card" {
                    header { h2 { "À regarder" } }
                    @for u in &attention {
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
            @if !deploys.is_empty() {
                section class="card" {
                    header { h2 { "Déploiements" } span { "3 derniers jours" } }
                    (deploy_table(&deploys))
                }
            }
            @if updates.iter().any(|u| u.scheduled()) {
                section class="card" {
                    header { h2 { "Prévues à la prochaine passe" } span { "Elles s’appliqueront toutes seules" } }
                    (update_table(&updates.iter().filter(|u| u.scheduled()).collect::<Vec<_>>()))
                }
            }
            dl class="kpis" {
                div { dt { "Vues" } dd { (recent.len()) } small { "depuis 24 h" } }
                div { dt { "Saines" } dd { (count("ok")) } small { "et " (count("untested")) " non testée(s)" } }
                div { dt { "En surveillance" } dd { (count("watching")) } small { "verdict à venir" } }
                div class=[(count("failed") + count("rolled_back") > 0).then_some("bad")] {
                    dt { "Échecs" } dd { (count("failed") + count("rolled_back")) }
                    small { (count("rolled_back")) " revenu(s) en arrière" }
                }
            }
            div class="cols" {
                (night(&updates, &app.config.checkpoint_seconds()?, at))
                section class="card" {
                    header { h2 { "Angles morts" } span { "Ce qui empêche de juger" } }
                    @if blind.is_empty() { p { "Aucun : chaque service a une preuve de santé et des notes." } }
                    dl class="kv" {
                        @for s in blind.iter().take(6) {
                            div {
                                dt { (name(&s.key)) }
                                dd {
                                    span class="pill warn" {
                                        @match (has_proof(&app, s), source_of(&app, s).is_some()) {
                                            (false, false) => "Ni sonde ni notes",
                                            (false, true) => "Aucune sonde",
                                            _ => "Notes à déclarer",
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
            section class="card" {
                header { h2 { "Verdicts de ce matin" } span { "Fenêtres terminées depuis 24 h" } }
                @if verdicts.is_empty() {
                    div class="empty" { b { "Aucun verdict encore" } "Le premier tombe 24 h après une mise à jour." }
                } @else {
                    (update_table(&verdicts))
                }
            }
        }
    };
    Ok(layout(&app, "/", "La relève", attention.len(), content))
}

fn deploy_table(deploys: &[Deploy]) -> Markup {
    html! {
        table {
            thead { tr { th { "Application" } th { "Résultat" } th { "Quand" } th { "Détail" } } }
            tbody {
                @for d in deploys {
                    tr {
                        td { b { (&d.name) } }
                        td {
                            @match d.outcome.as_deref() {
                                Some("ok") => span class="pill pos" { "Déployé" },
                                Some("unchanged") => span class="pill warn" { "Rien n’a changé" },
                                Some("failed") => span class="pill neg" { "Échec" },
                                _ => span class="pill" { "En cours" },
                            }
                        }
                        td data-l="Quand" { (when(d.at)) }
                        td data-l="Détail" { (d.detail.as_deref().unwrap_or("")) }
                    }
                }
            }
        }
    }
}

fn search(action: &str, tab: &str, q: &str) -> Markup {
    html! {
        form method="get" action=(action) class="find" {
            input type="hidden" name="tab" value=(tab);
            input type="search" name="q" value=(q) placeholder="Chercher un service…" aria-label="Chercher un service";
            button class="btn" type="submit" { "Chercher" }
        }
    }
}

fn update_table(updates: &[&Update]) -> Markup {
    html! {
        table {
            thead { tr { th { "Service" } th { "État" } th { "Version" } th { "Quand" } } }
            tbody {
                @for u in updates {
                    tr {
                        td { b { a href=(format!("/update/{}", u.id)) { (name(&u.key)) } } }
                        td { (pill(if u.scheduled() { "scheduled" } else { &u.status })) }
                        td data-l="Version" class="mono" { (version(u)) }
                        td data-l="Quand" { (when(u.applied_at)) }
                    }
                }
            }
        }
    }
}

fn tabs(base: &str, active: &str, entries: &[(&str, &str)]) -> Markup {
    html! {
        nav class="tabs" {
            @for (key, label) in entries {
                a href=(format!("{base}?tab={key}")) aria-current=[(*key == active).then_some("page")] { (label) }
            }
        }
    }
}

async fn history(State(app): State<Arc<App>>, Query(query): Query<HashMap<String, String>>) -> Page {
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

async fn detail(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Result<Response, Failure> {
    let Some(u) = app.store.update(id)? else {
        return Ok((StatusCode::NOT_FOUND, "Mise à jour inconnue.").into_response());
    };
    let offsets = app.config.checkpoint_seconds()?;
    let done = app.store.checkpoints(u.id)?;
    let link = u.notes_url.as_deref().filter(|l| l.starts_with("https://"));
    let short = |image: &str| image.trim_start_matches("sha256:").chars().take(12).collect::<String>();
    let content = html! {
        p class="crumb" { a href="/" { "La relève" } " / " (name(&u.key)) }
        div class="title" { h1 { (name(&u.key)) " " (version(&u)) } (pill(if u.scheduled() { "scheduled" } else { &u.status })) }
        @if u.status == "pending" {
            div class="btns actions" {
                (button(u.id, "apply", "Appliquer cette version", true))
                (button(u.id, "hold", "Garder en attente", false))
            }
        }
        @if u.status == "held" {
            div class="btns actions" { (button(u.id, "release", "Reproposer", false)) }
        }
        @if u.origin == "dozy" && matches!(u.status.as_str(), "watching" | "failed" | "ok" | "untested") {
            div class="btns actions" { (button(u.id, "rollback", "Revenir à la version précédente", false)) }
        }
        @if let Some(code) = &u.reason { p class="lede" { (reason(code)) } }
        @if let Some(error) = &u.last_error {
            p class="alert" role="alert" { "La dernière tentative n’a pas abouti : " (reason(error)) "." }
        }
        div class="stack" {
            div class="cols" {
                div class="column" {
                    section class="card" {
                        header {
                            h2 { "Ce qui change" }
                            @if u.notes_kind.as_deref() == Some("releases") { span { "Toutes les versions traversées" } }
                            span { @if u.summary.is_some() { "Résumé écrit par l’IA" } }
                        }
                        @if let Some(summary) = &u.summary {
                            p { (summary) }
                            @if let Some(risk) = &u.risk { p class="note" { "Risque estimé : " (risk) } }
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
                    @if !u.breaking.is_empty() {
                        section class="card" {
                            header { h2 { "Ce qui peut casser" } span { "Citations exactes des notes" } }
                            @for quote in &u.breaking { blockquote { "“" (quote) "”" } }
                        }
                    }
                }
                section class="card" {
                    header { h2 { "Les faits" } }
                    dl class="kv" {
                        div { dt { "Image" } dd class="mono" { (&u.image_ref) } }
                        div { dt { "Avant" } dd class="mono" { (short(&u.from_image)) } }
                        div { dt { "Après" } dd class="mono" { (short(&u.to_image)) } }
                        div { dt { "Appliquée" } dd { (when(u.applied_at)) } }
                        div { dt { "Vue par Dozy" } dd { (when(u.detected_at)) } }
                    }
                }
            }
            @if u.status != "done" { section class="card" {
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
                                    @match found.and_then(|c| c.health.as_deref()) { Some("") => "aucun healthcheck", Some(h) => (h), None => "—" }
                                }
                            }
                        }
                    }
                }
            }
            }
            @if let Some(log) = u.log_excerpt.as_deref().filter(|l| !l.is_empty()) {
                section class="card" {
                    header { h2 { "La preuve" } span { "Dernières lignes du journal, gardées sur cette machine" } }
                    pre { (log) }
                }
            }
        }
    };
    let needs = needs_attention(&app.store.since(now() - 3 * 86400)?, now()).len();
    Ok(layout(&app, "/", name(&u.key), needs, content).into_response())
}

async fn services(State(app): State<Arc<App>>, Query(query): Query<HashMap<String, String>>) -> Page {
    let at = now();
    let tab = query.get("tab").map(String::as_str).unwrap_or("all");
    let known = app.store.known()?;
    let blind = |s: &&Known| !has_proof(&app, s) || source_of(&app, s).is_none();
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
                        td { span class="pill" { (&s.state) } }
                        td data-l="Preuve" {
                            @if app.config.services.get(&s.key).is_some_and(|c| c.probe.is_some()) { "Sonde HTTP" }
                            @else if !s.health.is_empty() { "Healthcheck" }
                            @else { span class="pill warn" { "Aucune" } }
                        }
                        td data-l="Notes" class="mono" {
                            @match source_of(&app, s) { Some(repo) => (repo), None => span class="pill warn" { "À déclarer" } }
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

