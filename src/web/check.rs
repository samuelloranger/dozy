//! "Check now": look for new images without applying anything.

use super::security::refused;
use super::settings::Fields;
use crate::update::{self, Mode};
use crate::{App, now};
use axum::Form;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use std::sync::Arc;

/// Looks for new images in the background; the page shows the result when it reloads.
fn start_check(app: Arc<App>, only: Option<String>) {
    tokio::spawn(async move {
        let outcome = update::run(&app, Mode::Check, only.as_deref()).await;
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

pub(super) async fn check_all(State(app): State<Arc<App>>, Form(form): Fields) -> Response {
    if let Some(no) = refused(&form) {
        return no;
    }
    start_check(app, None);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    Redirect::to("/").into_response()
}

pub(super) async fn check_one(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, Form(form): Fields) -> Response {
    if let Some(no) = refused(&form) {
        return no;
    }
    start_check(app, Some(format!("{project}/{service}")));
    // One service is quick: give it a moment so that the page shows the answer.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    Redirect::to(&format!("/service/{project}/{service}")).into_response()
}
