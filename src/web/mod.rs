//! The pages. Rendered on the server, no JavaScript; maud escapes every value.

mod assets;
mod check;
mod detail;
mod history;
mod home;
mod layout;
mod machine;
mod night;
mod queries;
mod security;
mod service;
mod services;
mod settings;
mod widgets;

use crate::App;
use anyhow::Result;
use axum::http::header;
use axum::middleware;
use axum::{Router, routing::{get, post}};
use std::sync::Arc;

pub fn router(app: Arc<App>) -> Router {
    let pages = Router::new()
        .route("/", get(home::home))
        .route("/updates", get(history::history))
        .route("/update/{id}", get(detail::detail))
        .route("/update/{id}/{action}", post(detail::act))
        .route("/check", post(check::check_all))
        .route("/services", get(services::services))
        .route("/service/{project}/{service}", get(service::service))
        .route("/service/{project}/{service}/check", post(check::check_one))
        .route("/service/{project}/{service}/restart", get(service::confirm_restart).post(service::restart))
        .route("/service/{project}/{service}/settings", post(service::save_service))
        .route("/settings", get(settings::settings))
        .route("/settings/updates", post(settings::save_updates))
        .route("/settings/brain", post(settings::save_brain))
        .route("/settings/test", post(settings::test_brain))
        .route("/assets/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], assets::STYLE) }))
        .route("/assets/owl.svg", get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], assets::OWL) }))
        .route("/assets/{font}", get(assets::font))
        .layer(middleware::from_fn_with_state(app.clone(), security::require_login));
    Router::new()
        .route("/healthz", get(machine::health))
        // No login: the token is the credential, as it was for the tool Dozy replaces.
        .route("/api/webhooks/trigger/{token}", post(machine::webhook))
        .merge(pages)
        .layer(middleware::from_fn(security::security_headers))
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
