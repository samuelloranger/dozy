//! The web interface: a Svelte app (in `web/`) and the JSON it reads.

mod assets;
mod check;
mod detail;
mod events;
mod history;
mod home;
mod machine;
mod night;
mod planner;
mod push;
mod queries;
mod security;
mod service;
mod services;
mod settings;
mod shell;

use crate::App;
use anyhow::Result;
use axum::middleware;
use axum::{Router, routing::{get, post}};
use std::sync::Arc;

pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .route("/api/events", get(events::events))
        .route("/api/home", get(home::home))
        .route("/api/updates", get(history::history))
        .route("/api/decisions", get(history::decisions))
        .route("/api/update/{id}", get(detail::detail))
        .route("/api/update/{id}/force", post(detail::force))
        .route("/api/update/{id}/skip", post(detail::skip))
        .route("/api/update/{id}/unskip", post(detail::unskip))
        .route("/api/update/{id}/snooze", post(detail::snooze))
        .route("/api/update/{id}/unsnooze", post(detail::unsnooze))
        .route("/api/update/{id}/{action}", post(detail::act))
        .route("/api/plan", get(planner::plan))
        .route("/api/plan/apply", post(planner::apply))
        .route("/api/plan/schedule", post(planner::schedule))
        .route("/api/plan/cancel", post(planner::cancel))
        .route("/api/plan/dismiss", post(planner::dismiss))
        .route("/api/check", post(check::check_all))
        .route("/api/services", get(services::services))
        .route("/api/service/{project}/{service}", get(service::service))
        .route("/api/service/{project}/{service}/check", post(check::check_one))
        .route("/api/service/{project}/{service}/restart", post(service::restart))
        .route("/api/service/{project}/{service}/bump", post(service::bump))
        .route("/api/service/{project}/{service}/settings", post(service::save_service))
        .route("/api/service/{project}/{service}/pin", post(service::pin))
        .route("/api/service/{project}/{service}/unpin", post(service::unpin))
        .route("/api/settings", get(settings::settings))
        .route("/api/settings/updates", post(settings::save_updates))
        .route("/api/settings/general", post(settings::save_general))
        .route("/api/settings/brain", post(settings::save_brain))
        .route("/api/settings/test", post(settings::test_brain))
        .route("/api/settings/self-update/check", post(settings::self_update_check))
        .route("/api/settings/self-update/apply", post(settings::self_update_apply))
        .route("/api/push", get(push::status))
        .route("/api/push/subscribe", post(push::subscribe))
        .route("/api/push/unsubscribe", post(push::unsubscribe))
        .route("/api/push/test", post(push::test))
        .layer(middleware::from_fn(security::no_store));
    // Every address of a page gets the same document; the app reads the address.
    let pages = Router::new()
        .route("/", get(assets::index))
        .route("/updates", get(assets::index))
        .route("/update/{id}", get(assets::index))
        .route("/services", get(assets::index))
        .route("/service/{project}/{service}", get(assets::index))
        .route("/service/{project}/{service}/restart", get(assets::index))
        .route("/settings", get(assets::index))
        .route("/assets/app.js", get(assets::script))
        .route("/assets/style.css", get(assets::style))
        .route("/assets/{font}", get(assets::font))
        .merge(api)
        .layer(middleware::from_fn_with_state(app.clone(), security::require_login));
    Router::new()
        .route("/healthz", get(machine::health))
        // No login: iOS fetches these without the reverse proxy's login header when installing.
        .route("/manifest.webmanifest", get(assets::manifest))
        .route("/sw.js", get(assets::sw))
        .route("/apple-touch-icon.png", get(assets::apple_icon))
        .route("/assets/icons/{file}", get(assets::icon))
        .route("/assets/owl.svg", get(assets::owl))
        // No login: the per-hook token arrives in a header and never appears in the URL.
        .route("/api/webhooks/trigger/{name}", post(machine::webhook))
        .merge(pages)
        .layer(middleware::from_fn(security::security_headers))
        .with_state(app)
}

pub async fn serve(app: Arc<App>) -> Result<()> {
    let address = app.config().listen.clone();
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
    axum::serve(listener, router(app).into_make_service_with_connect_info::<std::net::SocketAddr>()).await?;
    Ok(())
}
