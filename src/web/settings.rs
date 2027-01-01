//! The global settings and the summarizer, plus what saving them involves.

use super::security::{actor, refused};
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

/// Applies a stored change in place.
pub(super) fn saved(app: &App, note: &str) -> Response {
    match app.reload() {
        Ok(()) => Json(json!({ "note": note })).into_response(),
        Err(e) => invalid(&format!("{e:#}")),
    }
}

/// A new binary only runs once the service manager starts it again.
fn restart_soon(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        app.restart.notify_one();
    });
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
/// persists it as the database overlay. `saved` then applies it.
pub(super) fn save_config_change(app: &App, change: toml::Table, actor: crate::store::Actor) -> Result<(), String> {
    let before = stored_overlay(app, "config_overlay").map_err(|e| format!("{e:#}"))?;
    let after = checked_overlay(app, change)?;
    store_overlay(app, &after)?;
    let mut fields = Vec::new();
    changed(&before, &after, "", &mut fields);
    journal_settings(app, actor, &fields);
    Ok(())
}

/// The settings that differ, by name only: values can be secrets.
fn changed(before: &toml::Table, after: &toml::Table, prefix: &str, out: &mut Vec<String>) {
    let blank = |v: Option<&toml::Value>| {
        v.is_none_or(|v| v.as_str() == Some("") || v.as_array().is_some_and(Vec::is_empty))
    };
    let empty = toml::Table::new();
    for key in before.keys().chain(after.keys()).collect::<std::collections::BTreeSet<_>>() {
        let (old, new) = (before.get(key), after.get(key));
        if old == new || (blank(old) && blank(new)) {
            continue;
        }
        let name = format!("{prefix}{key}");
        let table = |v: Option<&toml::Value>| v.map_or(Some(empty.clone()), |v| v.as_table().cloned());
        match (table(old), table(new)) {
            (Some(old), Some(new)) => changed(&old, &new, &format!("{name}."), out),
            _ => out.push(name),
        }
    }
}

/// One settings-change audit entry. Best-effort, like every journal write.
pub(super) fn journal_settings(app: &App, actor: crate::store::Actor, fields: &[String]) {
    if fields.is_empty() {
        return;
    }
    let entry = crate::store::NewDecision::new(crate::store::action::SETTINGS_CHANGE, actor)
        .reason(fields.join(", "));
    if let Err(e) = app.store.record_decision(&entry) {
        eprintln!("decisions audit: {e:#}");
    }
}

fn store_overlay(app: &App, overlay: &toml::Table) -> Result<(), String> {
    let text = config::overlay_text(overlay).map_err(|e| format!("{e:#}"))?;
    app.store.set_setting("config_overlay", &text).map_err(|e| format!("{e:#}"))
}

/// The overlay a change would give, validated and not yet persisted.
fn checked_overlay(app: &App, mut change: toml::Table) -> Result<toml::Table, String> {
    // Environment-managed fields are shown disabled; never bake their
    // current (environment) values into the database overlay, or removing
    // the variable would keep the override forever.
    for field in &app.config().managed_env {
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
    config::merged_overlay(&app.config_path, &current, change).map_err(|e| format!("{e:#}"))
}

fn secret_status(secret: &crate::config::Secret) -> serde_json::Value {
    // Presence and source only: a secret value is never rendered back.
    let source = if secret.token_env.is_some() {
        "env"
    } else if secret.env_file.is_some() {
        "file"
    } else if secret.token_command.is_some() {
        "command"
    } else {
        "page"
    };
    json!({ "set": secret.is_set(), "managed": secret.managed_externally(), "source": source })
}

pub(super) async fn settings(State(app): State<Arc<App>>) -> Reply {
    let brain = &app.brain();
    let backend = match brain.backend {
        Backend::None => "none",
        Backend::Openai => "openai",
        Backend::Opencode => "opencode",
    };
    let verification_services = app.store.known()?.iter().map(|known| {
        let cfg = app.config();
        let service = cfg.services.get(&known.key);
        json!({
            "key": known.key,
            "name": crate::notify::name(&known.key),
            "auto_rollback": if service.is_some_and(|s| s.auto_rollback) { "yes" } else { "no" },
            "stateful": service.is_some_and(|s| s.backup.is_some()),
        })
    }).collect::<Vec<_>>();
    let data = json!({
        "updates": {
            "update_at": app.config().update_at.as_deref().unwrap_or(""),
            "default_lane": match app.config().default_lane {
                crate::policy::Lane::Auto => "auto",
                crate::policy::Lane::Ask => "ask",
                crate::policy::Lane::Never => "never",
            },
            "min_age": app.config().min_age,
            "risk_threshold": app.config().risk_threshold.to_string(),
            "unknown_risk": app.config().unknown_risk.as_str(),
            "auto_rollback": if app.config().auto_rollback { "yes" } else { "no" },
            "verification_window": app.config().verification_window,
            "verification_log_errors": app.config().verification_log_errors.to_string(),
            "verification_health": if app.config().verification_health { "yes" } else { "no" },
            "verification_restarts": if app.config().verification_restarts { "yes" } else { "no" },
            "verification_probe": if app.config().verification_probe { "yes" } else { "no" },
            "verification_logs": if app.config().verification_logs { "yes" } else { "no" },
            "verification_services": verification_services,
            "planner_enabled": if app.config().planner_enabled { "yes" } else { "no" },
            "planner_max_batch": app.config().planner_max_batch.to_string(),
            "planner_window": app.config().planner_window.as_deref().unwrap_or(""),
            "digest_at": app.config().digest_at,
            "language": app.config().language,
            "self_update_check": if app.config().self_update_check { "yes" } else { "no" },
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
            "stacks_dir": app.config().stacks_dir.display().to_string(),
            "public_url": app.config().public_url.as_deref().unwrap_or(""),
            "interval": app.config().interval,
            "checkpoints": app.config().checkpoints.join(", "),
            "heartbeat_url": app.config().heartbeat_url.as_deref().unwrap_or(""),
            "backup_dir": app.config().backup_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "backup_max_age": app.config().backup_max_age,
            "ntfy_url": app.config().ntfy.as_ref().map(|n| n.url.as_str()).unwrap_or(""),
            "ntfy_topic": app.config().ntfy.as_ref().map(|n| n.topic.as_str()).unwrap_or(""),
            "ntfy_token": app.config().ntfy.as_ref().map(|n| secret_status(&n.token)).unwrap_or_else(|| json!({"set": false, "managed": false})),
            "github_token": secret_status(&app.config().github.token),
            "webhooks": app.config().webhooks.iter().map(|w| json!({
                "name": w.name, "project": w.project, "services": w.services.join(", "),
            })).collect::<Vec<_>>(),
        },
        "managed_env": app.config().managed_env,
        "brain_managed_env": app.brain().managed_env,
        "bootstrap": {
            "listen": app.config().listen,
            "data_dir": app.config().data_dir.display().to_string(),
            "auth_header": app.config().auth_header.as_deref().unwrap_or(""),
            "proxy_secret_set": app.config().proxy_secret.as_ref().is_some_and(|s| s.is_set()),
            "backup_command_set": app.config().backup_command.is_some(),
            "opencode_bin": app.brain().opencode_bin.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "opencode_data_dir": app.brain().opencode_data_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "config_path": app.config_path.display().to_string(),
        },
        "checkpoints": app.config().checkpoints.join(", "),
        "ntfy_topic": app.config().ntfy.as_ref().map(|n| &n.topic),
        "backup_max_age": app.config().backup_max_age,
        "checked_at": app.store.meta("checked_at")?.and_then(|v| v.parse::<i64>().ok()),
    });
    reply(&app, data)
}

/// The opt-ins the form changed, one `auto_rollback_service:<project/service>`
/// field per known service. Storing an unchanged one would shadow the config
/// file from then on. A service removed since the page loaded is ignored.
fn changed_opt_ins(form: &HashMap<String, String>, known: &[String], current: impl Fn(&str) -> bool) -> toml::Table {
    let mut services = toml::Table::new();
    for key in known {
        let Some(value) = form.get(&format!("auto_rollback_service:{key}")) else { continue };
        let wanted = value.trim() == "yes";
        if wanted != current(key) {
            services.insert(key.clone(), toml::Value::Table(table(vec![("auto_rollback", toml::Value::from(wanted))])));
        }
    }
    services
}

pub(super) async fn save_updates(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    // The risk threshold is a number; anything else is refused here with a
    // readable message instead of a TOML type error downstream.
    let threshold = field(&form, "risk_threshold");
    let threshold = if threshold.is_empty() {
        app.config().risk_threshold
    } else {
        match threshold.parse::<i64>() {
            Ok(value) => value,
            Err(_) => return invalid(s().err_risk_threshold),
        }
    };
    let unknown_risk = field(&form, "unknown_risk");
    if !unknown_risk.is_empty() && !["ask", "stateful", "never"].contains(&unknown_risk) {
        return invalid(s().err_unknown_risk);
    }
    // Verification settings (#19) live here, not in .env. Absent fields
    // (an older page) leave the stored values alone.
    let window = field(&form, "verification_window");
    if !window.is_empty() {
        match config::duration(window) {
            Ok(d) if (60..=86400).contains(&d.as_secs()) => {}
            _ => return invalid(s().err_verification_window),
        }
    }
    let log_errors = field(&form, "verification_log_errors");
    let log_errors = if log_errors.is_empty() {
        None
    } else {
        match log_errors.parse::<i64>() {
            Ok(value) if (1..=1000).contains(&value) => Some(value),
            _ => return invalid(s().err_verification_log_errors),
        }
    };
    // Planner settings (#18), Settings page only. Absent fields (an older
    // page) leave the stored values alone.
    let planner_max_batch = field(&form, "planner_max_batch");
    let planner_max_batch = if planner_max_batch.is_empty() {
        None
    } else {
        match planner_max_batch.parse::<i64>() {
            Ok(value) if (1..=50).contains(&value) => Some(value),
            _ => return invalid(s().err_planner_max_batch),
        }
    };
    let mut pairs = vec![
        ("update_at", toml::Value::from(field(&form, "update_at"))),
        ("digest_at", toml::Value::from(field(&form, "digest_at"))),
        ("default_lane", toml::Value::from(field(&form, "default_lane"))),
        ("min_age", toml::Value::from(field(&form, "min_age"))),
        ("risk_threshold", toml::Value::from(threshold)),
    ];
    if form.contains_key("planner_enabled") {
        pairs.push(("planner_enabled", toml::Value::from(field(&form, "planner_enabled") == "yes")));
    }
    if let Some(value) = planner_max_batch {
        pairs.push(("planner_max_batch", toml::Value::from(value)));
    }
    if form.contains_key("planner_window") {
        pairs.push(("planner_window", toml::Value::from(field(&form, "planner_window"))));
    }
    if form.contains_key("auto_rollback") {
        pairs.push(("auto_rollback", toml::Value::from(field(&form, "auto_rollback") == "yes")));
    }
    if !window.is_empty() {
        pairs.push(("verification_window", toml::Value::from(window)));
    }
    if let Some(value) = log_errors {
        pairs.push(("verification_log_errors", toml::Value::from(value)));
    }
    for key in ["verification_health", "verification_restarts", "verification_probe", "verification_logs"] {
        if form.contains_key(key) {
            pairs.push((key, toml::Value::from(field(&form, key) == "yes")));
        }
    }
    // Per-service auto-rollback opt-ins, default off.
    let known: Vec<String> = app.store.known().map(|all| all.into_iter().map(|k| k.key).collect()).unwrap_or_default();
    let service_pairs = changed_opt_ins(&form, &known, |key| {
        app.config().services.get(key).is_some_and(|s| s.auto_rollback)
    });
    if !service_pairs.is_empty() {
        pairs.push(("services", toml::Value::Table(service_pairs)));
    }
    if !unknown_risk.is_empty() {
        pairs.push(("unknown_risk", toml::Value::from(unknown_risk)));
    }
    // Absent or empty means "unchanged": normalizing "" would flip fr to en.
    if !field(&form, "language").is_empty() {
        pairs.push(("language", toml::Value::from(config::normalize_language(field(&form, "language")))));
    }
    if form.contains_key("self_update_check") {
        pairs.push(("self_update_check", toml::Value::from(field(&form, "self_update_check") == "yes")));
    }
    let change = table(pairs);
    let _saving = app.saving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match save_config_change(&app, change, actor(&app, &headers)) {
        Ok(()) => saved(&app, ""),
        Err(e) => invalid(&e),
    }
}


/// Where a token rotated in the page is stored, encrypted.
fn secret_path(app: &App, name: &str) -> std::path::PathBuf {
    app.config().data_dir.join("secrets").join(name)
}

fn token_file(path: &std::path::Path) -> toml::Value {
    toml::Value::from(path.display().to_string())
}

fn list(text: &str) -> toml::Value {
    toml::Value::Array(text.split(',').map(str::trim).filter(|v| !v.is_empty()).map(toml::Value::from).collect())
}

/// The General, ntfy and webhook forms. Each sends only its own fields, and a
/// field that is absent is left as it is.
pub(super) async fn save_general(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let _saving = app.saving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut pairs = Vec::new();
    for key in ["stacks_dir", "public_url", "interval", "heartbeat_url", "backup_dir", "backup_max_age"] {
        if form.contains_key(key) {
            pairs.push((key, toml::Value::from(field(&form, key))));
        }
    }
    if form.contains_key("checkpoints") {
        pairs.push(("checkpoints", list(field(&form, "checkpoints"))));
    }
    // Written only once the whole change is known to be valid.
    let mut secrets: Vec<(std::path::PathBuf, String)> = Vec::new();
    let mut note = "";
    let mut forget_ntfy_token = false;
    let mut disabled_url = None;
    if form.contains_key("ntfy_url") {
        let url = field(&form, "ntfy_url");
        let topic = field(&form, "ntfy_topic");
        let from_env = |name: &str| app.config().managed_env.iter().any(|f| f == name);
        let env = from_env("ntfy_url") || from_env("ntfy_topic");
        if !env && url.is_empty() != topic.is_empty() {
            return Ok(invalid(s().api_ntfy_pair));
        }
        // Turning ntfy off does not forget where the token used to go.
        let previous = match &app.config().ntfy {
            Some(ntfy) => Some(ntfy.url.clone()),
            None => app.store.meta("ntfy_bound_url")?,
        };
        let moved = !from_env("ntfy_url")
            && !url.is_empty()
            && previous.as_deref().is_some_and(|p| !p.is_empty() && p.trim_end_matches('/') != url.trim_end_matches('/'));
        let external = app.config().ntfy.as_ref().is_some_and(|n| n.token.managed_externally())
            || config::Config::external_ntfy_token(&app.config_path)?;
        let token = field(&form, "ntfy_token");
        let mut ntfy = vec![("url", toml::Value::from(url)), ("topic", toml::Value::from(topic))];
        if !env && url.is_empty() && topic.is_empty() {
            // Off: the stored token goes too, instead of coming back later.
            ntfy.push(("token_file", toml::Value::from("")));
            forget_ntfy_token = true;
            disabled_url = previous;
        } else if !token.is_empty() {
            if external {
                return Ok(invalid(s().api_secret_external));
            }
            let path = secret_path(&app, "ntfy.token");
            ntfy.push(("token_file", token_file(&path)));
            secrets.push((path, token.to_string()));
        } else if moved && external {
            return Ok(invalid(s().api_address_locked));
        } else if moved && app.config().ntfy.as_ref().is_some_and(|n| n.token.token_file.is_some()) {
            // Whoever can reach this page must not be able to send the stored token somewhere else.
            ntfy.push(("token_file", toml::Value::from("")));
            forget_ntfy_token = true;
            note = s().api_ntfy_token_dropped;
        }
        pairs.push(("ntfy", toml::Value::Table(table(ntfy))));
    }
    let token = field(&form, "github_token");
    if !token.is_empty() {
        if app.config().github.token.managed_externally() {
            return Ok(invalid(s().api_secret_external));
        }
        let path = secret_path(&app, "github.token");
        pairs.push(("github", toml::Value::Table(table(vec![("token_file", token_file(&path))]))));
        secrets.push((path, token.to_string()));
    }
    // Webhooks: add/replace by name, or remove by name. Only the SHA-256 of a
    // token is stored; an empty token keeps the existing digest.
    let hook_name = field(&form, "webhook_name");
    if !hook_name.is_empty() {
        // A new name ends up in its address; older ones stay editable and removable.
        let new = app.config().webhooks.iter().all(|w| w.name != hook_name);
        let dots = matches!(hook_name, "." | ".."); // normalised away in an address
        if new && (dots || !hook_name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))) {
            return Ok(invalid(s().api_webhook_name));
        }
        use sha2::{Digest, Sha256};
        let mut hooks: Vec<toml::Value> = app
            .config()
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
                match app.config().webhooks.iter().find(|w| w.name == hook_name) {
                    Some(existing) => existing.token_sha256.clone(),
                    None => return Ok(invalid("a new webhook needs a token")),
                }
            } else {
                Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
            };
            let services = list(field(&form, "webhook_services"));
            if field(&form, "webhook_project").is_empty() || services.as_array().is_some_and(Vec::is_empty) {
                return Ok(invalid("a webhook needs a project and at least one service"));
            }
            hooks.push(toml::Value::Table(table(vec![
                ("name", toml::Value::from(hook_name)),
                ("token_sha256", toml::Value::from(digest)),
                ("project", toml::Value::from(field(&form, "webhook_project"))),
                ("services", services),
            ])));
        }
        pairs.push(("webhooks", toml::Value::Array(hooks)));
    }
    let overlay = match checked_overlay(&app, table(pairs)) {
        Ok(overlay) => overlay,
        Err(e) => return Ok(invalid(&e)),
    };
    for (path, value) in secrets {
        crate::config::secrets::encrypt_to_file(&path, &value)?;
    }
    let mut fields = Vec::new();
    changed(&stored_overlay(&app, "config_overlay")?, &overlay, "", &mut fields);
    // A token replaced in place changes no setting: name it all the same.
    for name in ["ntfy_token", "github_token"] {
        if !field(&form, name).is_empty() {
            fields.push(name.to_string());
        }
    }
    if let Err(e) = store_overlay(&app, &overlay) {
        return Ok(invalid(&e));
    }
    if forget_ntfy_token {
        // Already gone is what was asked.
        let _ = std::fs::remove_file(secret_path(&app, "ntfy.token"));
    }
    if let Some(url) = disabled_url {
        app.store.set_meta("ntfy_bound_url", &url)?;
    }
    journal_settings(&app, actor(&app, &headers), &fields);
    Ok(saved(&app, note))
}

pub(super) async fn save_brain(State(app): State<Arc<App>>, headers: HeaderMap, Json(form): Fields) -> Result<Response, Failure> {
    if let Some(no) = refused(&headers) {
        return Ok(no);
    }
    let _saving = app.saving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut next: Brain = (*app.brain()).clone();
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
    let previous = next.base_url.as_deref().map(|u| u.trim_end_matches('/'));
    let had_address = previous.is_some();
    let moved = base_url.as_deref() != previous;
    next.base_url = base_url;
    let mut note = "";
    let key = field(&form, "key");
    let external = next.key_managed_externally();
    if external && !key.is_empty() {
        return Ok(invalid(s().api_secret_external));
    }
    if external && moved && had_address {
        return Ok(invalid(s().api_address_locked));
    }
    let key_path = secret_path(&app, "llm.key");
    if !key.is_empty() {
        next.api_key_file = Some(key_path.clone());
    } else if moved && next.api_key_file.is_some() {
        // Whoever can reach this page must not be able to send the stored key somewhere else.
        next.api_key_file = None;
        note = s().api_address_changed;
    }
    // Persist as the database overlay; bootstrap opencode paths stay in the file.
    let persisted = (|| -> Result<(), String> {
        let text = toml::to_string(&next).map_err(|e| e.to_string())?;
        let mut overlay = config::parse_overlay(&text).map_err(|e| format!("{e:#}"))?;
        for key in Brain::bootstrap_keys() {
            overlay.remove(key);
        }
        overlay.remove("api_key_env");
        // Same rule as config: do not bake environment values into the
        // overlay; keep whatever the database already had for those fields.
        if !app.brain().managed_env.is_empty() {
            let existing = stored_overlay(&app, "brain_overlay").map_err(|e| format!("{e:#}"))?;
            for field in &app.brain().managed_env {
                let key = if field == "api_key" { "api_key_file" } else { field.as_str() };
                match existing.get(key) {
                    Some(value) => {
                        overlay.insert(key.to_string(), value.clone());
                    }
                    None => {
                        overlay.remove(key);
                    }
                }
            }
        }
        Brain::apply_overlay(&app.config_path.with_file_name("brain.toml"), &overlay).map_err(|e| format!("{e:#}"))?;
        if !key.is_empty() {
            crate::config::secrets::encrypt_to_file(&key_path, key).map_err(|e| format!("{e:#}"))?;
        }
        let mut fields = Vec::new();
        let before = stored_overlay(&app, "brain_overlay").map_err(|e| format!("{e:#}"))?;
        changed(&before, &overlay, "brain.", &mut fields);
        if !key.is_empty() {
            fields.push("brain.api_key".to_string());
        }
        let text = config::overlay_text(&overlay).map_err(|e| format!("{e:#}"))?;
        app.store.set_setting("brain_overlay", &text).map_err(|e| format!("{e:#}"))?;
        journal_settings(&app, actor(&app, &headers), &fields);
        Ok(())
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
    let outcome = brain::assess(&app.brain(), &app.http, &app.store, &app.config().data_dir, &app.config().language, &request).await;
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
    app.config().github.token.read().ok().flatten()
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
    let entry = crate::store::NewDecision::new(crate::store::action::SELF_UPDATE, actor(&app, &headers))
        .reason(format!("{} -> {}", crate::version::CURRENT, available.tag));
    let record = || {
        if let Err(e) = app.store.record_decision(&entry) {
            eprintln!("decisions audit: {e:#}");
        }
    };
    if std::env::var_os("INVOCATION_ID").is_some() {
        if let Err(e) = crate::self_update::spawn_verifier(&binary, &app.config().listen, &available.tag, &app.config().language) {
            // No verifier, no blind restart: put the previous binary back and
            // keep running it. The recorded tag stays, so the banner remains.
            let _ = crate::self_update::rollback_binary();
            return invalid(&crate::i18n::fill(s().self_update_verifier_failed, &[("error", format!("{e:#}"))]));
        }
        record();
        let _ = app.store.set_meta("self_update_available", "");
        restart_soon(&app);
        Json(json!({ "note": s().api_self_update_restarting })).into_response()
    } else {
        record();
        let _ = app.store.set_meta("self_update_available", "");
        Json(json!({ "note": s().api_self_update_manual_restart })).into_response()
    }
}

#[cfg(test)]
mod opt_in_tests {
    use super::*;

    #[test]
    fn only_a_changed_opt_in_is_stored() {
        let form: HashMap<String, String> = [("p/on", "yes"), ("p/off", "no"), ("p/new", "yes"), ("p/gone", "yes")]
            .into_iter()
            .map(|(key, value)| (format!("auto_rollback_service:{key}"), value.to_string()))
            .collect();
        let known = ["p/on", "p/off", "p/new", "p/absent"].map(String::from);
        let changed = changed_opt_ins(&form, &known, |key| key == "p/on");
        assert_eq!(changed.keys().collect::<Vec<_>>(), ["p/new"]);
    }
}
