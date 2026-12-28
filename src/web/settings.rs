//! The global settings and the summarizer, plus what saving them involves.

use super::security::refused;
use super::shell::{Failure, Reply, error, reply};
use crate::config::{self, Backend, Brain};
use crate::i18n::s;
use crate::{App, brain};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) type Fields = Json<HashMap<String, String>>;

pub(super) fn field<'a>(form: &'a HashMap<String, String>, name: &str) -> &'a str {
    form.get(name).map_or("", |v| v.trim())
}

/// Settings are read at start: finish what is in progress, exit, and let systemd start again.
pub(super) fn saved(app: &Arc<App>, note: &str) -> Response {
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        app.reload.notify_one();
    });
    Json(json!({ "note": note })).into_response()
}

fn invalid(message: &str) -> Response {
    error(StatusCode::UNPROCESSABLE_ENTITY, message)
}

pub(super) fn table(pairs: Vec<(&str, toml::Value)>) -> toml::Table {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn stored_overlay(app: &App, key: &str) -> anyhow::Result<toml::Table> {
    match app.store.setting(key)? {
        Some(text) => Ok(config::parse_overlay(&text)?),
        None => Ok(toml::Table::new()),
    }
}

/// Validates a settings-page change against the whole configuration, then
/// persists it as the database overlay. Saving restarts Dozy (see `saved`),
/// so every field here is restart-required by construction.
pub(super) fn save_config_change(app: &App, mut change: toml::Table) -> Result<(), String> {
    // Environment-managed fields are shown disabled; never bake their
    // current (environment) values into the database overlay, or removing
    // the variable would keep the override forever.
    for field in &app.config.managed_env {
        match field.as_str() {
            "ntfy_url" | "ntfy_topic" | "ntfy_token" => {
                if let Some(toml::Value::Table(ntfy)) = change.get_mut("ntfy") {
                    ntfy.remove(match field.as_str() {
                        "ntfy_url" => "url",
                        "ntfy_topic" => "topic",
                        _ => "token_file",
                    });
                }
            }
            "github_token" => {
                change.remove("github");
            }
            other => {
                change.remove(other);
            }
        }
    }
    let current = stored_overlay(app, "config_overlay").map_err(|e| format!("{e:#}"))?;
    let overlay = config::merged_overlay(&app.config_path, &current, change).map_err(|e| format!("{e:#}"))?;
    let text = config::overlay_text(&overlay).map_err(|e| format!("{e:#}"))?;
    app.store.set_setting("config_overlay", &text).map_err(|e| format!("{e:#}"))
}

fn secret_status(secret: &crate::config::Secret) -> serde_json::Value {
    // Presence and source only: a secret value is never rendered back.
    json!({ "set": secret.is_set(), "managed": secret.managed_externally() })
}

pub(super) async fn settings(State(app): State<Arc<App>>) -> Reply {
    let brain = &app.brain;
    let backend = match brain.backend {
        Backend::None => "none",
        Backend::Openai => "openai",
        Backend::Opencode => "opencode",
    };
    let data = json!({
        "updates": {
            "update_at": app.config.update_at.as_deref().unwrap_or(""),
            "default_lane": match app.config.default_lane {
                crate::policy::Lane::Auto => "auto",
                crate::policy::Lane::Ask => "ask",
                crate::policy::Lane::Never => "never",
            },
            "min_age": app.config.min_age,
            "auto_rollback": if app.config.auto_rollback { "yes" } else { "no" },
            "digest_at": app.config.digest_at,
            "language": app.config.language,
            "self_update_check": if app.config.self_update_check { "yes" } else { "no" },
        },
        "self_update": {
            "current": crate::version::CURRENT,
            "available": crate::self_update::served_available(app.store.meta("self_update_available")?),
            "checked_at": app.store.meta("self_update_checked_at")?.and_then(|v| v.parse::<i64>().ok()),
        },
        "brain": {
            "backend": backend,
            "base_url": brain.base_url.as_deref().unwrap_or(""),
            "model": brain.model,
            "timeout": brain.timeout,
            "max_input_chars": brain.max_input_chars.to_string(),
            "key_set": brain.key_is_set(),
            "key_managed": brain.key_managed_externally(),
        },
        "general": {
            "stacks_dir": app.config.stacks_dir.display().to_string(),
            "public_url": app.config.public_url.as_deref().unwrap_or(""),
            "interval": app.config.interval,
            "checkpoints": app.config.checkpoints.join(", "),
            "heartbeat_url": app.config.heartbeat_url.as_deref().unwrap_or(""),
            "backup_dir": app.config.backup_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "backup_max_age": app.config.backup_max_age,
            "ntfy_url": app.config.ntfy.as_ref().map(|n| n.url.as_str()).unwrap_or(""),
            "ntfy_topic": app.config.ntfy.as_ref().map(|n| n.topic.as_str()).unwrap_or(""),
            "ntfy_token": app.config.ntfy.as_ref().map(|n| secret_status(&n.token)).unwrap_or_else(|| json!({"set": false, "managed": false})),
            "github_token": secret_status(&app.config.github.token),
            "webhooks": app.config.webhooks.iter().map(|w| json!({
                "name": w.name, "project": w.project, "services": w.services.join(", "),
            })).collect::<Vec<_>>(),
        },
        "managed_env": app.config.managed_env,
        "brain_managed_env": app.brain.managed_env,
        "bootstrap": {
            "listen": app.config.listen,
            "data_dir": app.config.data_dir.display().to_string(),
            "auth_header": app.config.auth_header.as_deref().unwrap_or(""),
            "proxy_secret_set": app.config.proxy_secret.as_ref().is_some_and(|s| s.is_set()),
            "backup_command_set": app.config.backup_command.is_some(),
            "opencode_bin": app.brain.opencode_bin.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "opencode_data_dir": app.brain.opencode_data_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "config_path": app.config_path.display().to_string(),
        },
        "checkpoints": app.config.checkpoints.join(", "),
        "ntfy_topic": app.config.ntfy.as_ref().map(|n| &n.topic),
        "backup_max_age": app.config.backup_max_age,
        "checked_at": app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok()),
    });
    reply(&app, data)
}

pub(super) async fn save_updates(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let mut pairs = vec![
        ("update_at", toml::Value::from(field(&form, "update_at"))),
        ("digest_at", toml::Value::from(field(&form, "digest_at"))),
        ("default_lane", toml::Value::from(field(&form, "default_lane"))),
        ("min_age", toml::Value::from(field(&form, "min_age"))),
        ("auto_rollback", toml::Value::from(field(&form, "auto_rollback") == "yes")),
    ];
    // Absent or empty means "unchanged": normalizing "" would flip fr to en.
    if !field(&form, "language").is_empty() {
        pairs.push(("language", toml::Value::from(config::normalize_language(field(&form, "language")))));
    }
    if form.contains_key("self_update_check") {
        pairs.push(("self_update_check", toml::Value::from(field(&form, "self_update_check") == "yes")));
    }
    let change = table(pairs);
    match save_config_change(&app, change) {
        Ok(()) => saved(&app, ""),
        Err(e) => invalid(&e),
    }
}


fn write_secret(app: &App, name: &str, value: &str) -> anyhow::Result<std::path::PathBuf> {
    let dir = app.config.data_dir.join("secrets");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    // Encrypted at rest (AES-256-GCM, master key beside it, both 0600).
    crate::config::secrets::encrypt_to_file(&path, value)?;
    Ok(path)
}

/// A rotated token replaces the source with a private file under the data
/// directory. An externally managed source (env/file/command) wins and the
/// page must not silently override it.
fn rotated_secret(app: &App, form: &HashMap<String, String>, field_name: &str, file_name: &str, managed: bool) -> Result<Option<toml::Table>, String> {
    let value = field(form, field_name);
    if value.is_empty() {
        return Ok(None);
    }
    if managed {
        return Err("this secret is managed by the environment".into());
    }
    let path = write_secret(app, file_name, value).map_err(|e| format!("{e:#}"))?;
    Ok(Some(table(vec![("token_file", toml::Value::from(path.display().to_string()))])))
}

pub(super) async fn save_general(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let checkpoints: Vec<toml::Value> = field(&form, "checkpoints")
        .split(',')
        .map(|v| toml::Value::from(v.trim()))
        .filter(|v| !v.as_str().unwrap_or("").is_empty())
        .collect();
    let mut pairs = vec![
        ("stacks_dir", toml::Value::from(field(&form, "stacks_dir"))),
        ("public_url", toml::Value::from(field(&form, "public_url"))),
        ("interval", toml::Value::from(field(&form, "interval"))),
        ("checkpoints", toml::Value::Array(checkpoints)),
        ("heartbeat_url", toml::Value::from(field(&form, "heartbeat_url"))),
        ("backup_dir", toml::Value::from(field(&form, "backup_dir"))),
        ("backup_max_age", toml::Value::from(field(&form, "backup_max_age"))),
    ];
    // ntfy: url+topic together, or both empty to disable. The token itself is
    // only ever written to a private file; the overlay names that file.
    let mut ntfy = vec![
        ("url", toml::Value::from(field(&form, "ntfy_url"))),
        ("topic", toml::Value::from(field(&form, "ntfy_topic"))),
    ];
    match rotated_secret(&app, &form, "ntfy_token", "ntfy.token", app.config.ntfy.as_ref().is_some_and(|n| n.token.managed_externally())) {
        Ok(Some(secret)) => ntfy.extend(secret.into_iter()),
        Ok(None) => {}
        Err(e) => return invalid(&e),
    }
    if field(&form, "ntfy_url").is_empty() && field(&form, "ntfy_topic").is_empty() {
        // Disabling ntfy deletes the stored token instead of letting it
        // resurrect on re-enable. An externally managed token is not ours
        // to delete; the overlay simply stops naming a file.
        if !app.config.ntfy.as_ref().is_some_and(|n| n.token.managed_externally()) {
            let _ = std::fs::remove_file(app.config.data_dir.join("secrets").join("ntfy.token"));
        }
        ntfy.retain(|(key, _)| key != "token_file");
        ntfy.push(("token_file", toml::Value::from("")));
    }
    pairs.push(("ntfy", toml::Value::Table(table(ntfy))));
    match rotated_secret(&app, &form, "github_token", "github.token", app.config.github.token.managed_externally()) {
        Ok(Some(secret)) => pairs.push(("github", toml::Value::Table(secret))),
        Ok(None) => {}
        Err(e) => return invalid(&e),
    }
    // Webhooks: add/replace by name, or remove by name. Only the SHA-256 of a
    // token is stored; an empty token keeps the existing digest.
    let hook_name = field(&form, "webhook_name");
    if !hook_name.is_empty() {
        use sha2::{Digest, Sha256};
        let mut hooks: Vec<toml::Value> = app
            .config
            .webhooks
            .iter()
            .filter(|w| w.name != hook_name)
            .map(|w| {
                toml::Value::Table(table(vec![
                    ("name", toml::Value::from(w.name.as_str())),
                    ("token_sha256", toml::Value::from(w.token_sha256.as_str())),
                    ("project", toml::Value::from(w.project.as_str())),
                    ("services", toml::Value::Array(w.services.iter().map(|s| toml::Value::from(s.as_str())).collect())),
                ]))
            })
            .collect();
        if field(&form, "webhook_remove") != "yes" {
            let token = field(&form, "webhook_token");
            let digest = if token.is_empty() {
                match app.config.webhooks.iter().find(|w| w.name == hook_name) {
                    Some(existing) => existing.token_sha256.clone(),
                    None => return invalid("a new webhook needs a token"),
                }
            } else {
                Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
            };
            let services: Vec<toml::Value> = field(&form, "webhook_services")
                .split(',')
                .map(|v| toml::Value::from(v.trim()))
                .filter(|v| !v.as_str().unwrap_or("").is_empty())
                .collect();
            if field(&form, "webhook_project").is_empty() || services.is_empty() {
                return invalid("a webhook needs a project and at least one service");
            }
            hooks.push(toml::Value::Table(table(vec![
                ("name", toml::Value::from(hook_name)),
                ("token_sha256", toml::Value::from(digest)),
                ("project", toml::Value::from(field(&form, "webhook_project"))),
                ("services", toml::Value::Array(services)),
            ])));
        }
        pairs.push(("webhooks", toml::Value::Array(hooks)));
    }
    match save_config_change(&app, table(pairs)) {
        Ok(()) => saved(&app, ""),
        Err(e) => invalid(&e),
    }
}

pub(super) async fn save_brain(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let mut next: Brain = app.brain.clone();
    next.backend = match field(&form, "backend") {
        "openai" => Backend::Openai,
        "opencode" => Backend::Opencode,
        _ => Backend::None,
    };
    next.model = field(&form, "model").to_string();
    if !field(&form, "timeout").is_empty() {
        next.timeout = field(&form, "timeout").to_string();
    }
    if !field(&form, "max_input_chars").is_empty() {
        match field(&form, "max_input_chars").parse::<usize>() {
            Ok(value) if value > 0 => next.max_input_chars = value,
            _ => return Ok(invalid("max_input_chars must be a positive number")),
        }
    }
    let base_url = Some(field(&form, "base_url").trim_end_matches('/').to_string()).filter(|u| !u.is_empty());
    if let Some(url) = &base_url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Ok(invalid(s().api_address_scheme));
    }
    let moved = base_url != next.base_url;
    next.base_url = base_url;
    let mut note = "";
    let key = field(&form, "key");
    if !key.is_empty() && next.key_managed_externally() {
        return Ok(invalid("this secret is managed by the environment"));
    }
    if !key.is_empty() {
        let path = app.config.data_dir.join("secrets").join("llm.key");
        crate::config::secrets::encrypt_to_file(&path, key)?;
        next.api_key_file = Some(path);
        next.api_key_env = None;
    } else if moved && (next.api_key_file.is_some() || next.api_key_env.is_some()) {
        // Whoever can reach this page must not be able to send the stored key somewhere else.
        next.api_key_file = None;
        next.api_key_env = None;
        note = s().api_address_changed;
    }
    // Persist as the database overlay; bootstrap opencode paths stay in the file.
    let persisted = (|| -> Result<(), String> {
        let text = toml::to_string(&next).map_err(|e| e.to_string())?;
        let mut overlay = config::parse_overlay(&text).map_err(|e| format!("{e:#}"))?;
        for key in Brain::bootstrap_keys() {
            overlay.remove(key);
        }
        // Same rule as config: do not bake environment values into the
        // overlay; keep whatever the database already had for those fields.
        if !app.brain.managed_env.is_empty() {
            let existing = stored_overlay(app, "brain_overlay").map_err(|e| format!("{e:#}"))?;
            for field in &app.brain.managed_env {
                let keys: Vec<&str> = if field == "api_key" {
                    vec!["api_key_env", "api_key_file"]
                } else {
                    vec![field.as_str()]
                };
                for key in keys {
                    match existing.get(*key) {
                        Some(value) => {
                            overlay.insert(key.to_string(), value.clone());
                        }
                        None => {
                            overlay.remove(*key);
                        }
                    }
                }
            }
        }
        Brain::apply_overlay(&app.config_path.with_file_name("brain.toml"), &overlay).map_err(|e| format!("{e:#}"))?;
        let text = config::overlay_text(&overlay).map_err(|e| format!("{e:#}"))?;
        app.store.set_setting("brain_overlay", &text).map_err(|e| format!("{e:#}"))
    })();
    Ok(match persisted {
        Ok(()) => saved(&app, note),
        Err(e) => invalid(&e),
    })
}

pub(super) async fn test_brain(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let request = brain::Request { service: "exemple", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
    let _one = app.summarizing.lock().await;
    let started = std::time::Instant::now();
    let outcome = brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, &app.config.language, &request).await;
    Json(match outcome {
        Ok(a) => json!({
            "seconds": started.elapsed().as_secs_f64(),
            "risk": a.risk.to_string(),
            "summary": a.summary,
            "breaking": a.breaking,
        }),
        Err(e) => json!({ "failure": format!("{e:#}") }),
    })
    .into_response()
}

fn github_token(app: &App) -> Option<String> {
    // DOZY_GITHUB_TOKEN / GITHUB_TOKEN are folded into the config as an
    // environment source (and badged in the page), so this reads every path:
    // UI-rotated encrypted file, file, env file, command, environment.
    app.config.github.token.read().ok().flatten()
}

/// Records what the latest release is, without installing anything.
pub(super) async fn self_update_check(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    match crate::self_update::check(&app.http, github_token(&app).as_deref()).await {
        Ok(available) => {
            let tag = available.map(|a| a.tag).unwrap_or_default();
            let _ = app.store.set_meta("self_update_available", &tag);
            let _ = app.store.set_meta("self_update_checked_at", &crate::now().to_string());
            Json(json!({ "available": if tag.is_empty() { None } else { Some(tag) }, "current": crate::version::CURRENT })).into_response()
        }
        Err(e) => invalid(&format!("{e:#}")),
    }
}

/// The owner's approval from the page: install the verified binary, then exit so the
/// service manager starts the new one. Like the CLI path, the new binary is
/// health-checked and rolled back when it does not answer — here by a detached
/// verifier (see `self_update::spawn_verifier`), since this process has to exit
/// for the restart to happen. Without systemd, say a manual restart is needed
/// instead of exiting into nothing; that restart is then unverified.
pub(super) async fn self_update_apply(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    let token = github_token(&app);
    let available = match crate::self_update::check(&app.http, token.as_deref()).await {
        Ok(Some(available)) => available,
        Ok(None) => return invalid(&crate::i18n::fill(s().self_update_up_to_date, &[("version", crate::version::CURRENT.to_string())])),
        Err(e) => return invalid(&format!("{e:#}")),
    };
    let binary = match crate::self_update::apply(&app.http, token.as_deref(), &available).await {
        Ok(binary) => binary,
        Err(e) => return invalid(&format!("{e:#}")),
    };
    if std::env::var_os("INVOCATION_ID").is_some() {
        if let Err(e) = crate::self_update::spawn_verifier(&binary, &app.config.listen, &available.tag, &app.config.language) {
            // No verifier, no blind restart: put the previous binary back and
            // keep running it. The recorded tag stays, so the banner remains.
            let _ = crate::self_update::rollback_binary();
            return invalid(&crate::i18n::fill(s().self_update_verifier_failed, &[("error", format!("{e:#}"))]));
        }
        let _ = app.store.set_meta("self_update_available", "");
        saved(&app, s().api_self_update_restarting)
    } else {
        let _ = app.store.set_meta("self_update_available", "");
        Json(json!({ "note": s().api_self_update_manual_restart })).into_response()
    }
}
