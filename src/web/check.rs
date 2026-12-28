//! "Check now": look for new images without applying anything.

use super::security::refused;
use crate::i18n::{fill, s};
use crate::update::{self, Mode};
use crate::{App, now};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// Removes the in-flight marker even if the background task panics.
struct Checked(Arc<App>, String);

impl Drop for Checked {
    fn drop(&mut self) {
        self.0
            .checking
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.1);
    }
}

/// True while a check started from the page is running, for `key` when one is given.
pub(super) fn checking(app: &App, key: Option<&str>) -> bool {
    let running = app.checking.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match key {
        Some(key) => running.contains("*") || running.contains(key),
        None => !running.is_empty(),
    }
}

/// Looks for new images in the background; the page shows the result when the store changes.
fn start_check(app: Arc<App>, only: Option<String>) {
    let marker = only.clone().unwrap_or_else(|| "*".to_string());
    app.checking
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(marker.clone());
    tokio::spawn(async move {
        let done = Checked(app.clone(), marker);
        let outcome = update::run(&app, Mode::Check, only.as_deref()).await;
        let summary = match outcome {
            Ok(report) if report.is_empty() => s().check_nothing_new.to_string(),
            Ok(report) => report.join(" · "),
            Err(e) => fill(s().check_failed, &[("error", format!("{e:#}"))]),
        };
        // Clear the marker first: the store write below wakes the pages, which then see it is over.
        drop(done);
        for (key, value) in [("checked_at", now().to_string()), ("check_report", summary)] {
            if let Err(e) = app.store.set_meta(key, &value) {
                eprintln!("check: {e:#}");
            }
        }
    });
}

pub(super) async fn check_all(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    start_check(app, None);
    StatusCode::NO_CONTENT.into_response()
}

pub(super) async fn check_one(State(app): State<Arc<App>>, Path((project, service)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&headers) {
        return no;
    }
    start_check(app, Some(format!("{project}/{service}")));
    StatusCode::NO_CONTENT.into_response()
}
