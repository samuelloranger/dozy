//! The updates and deployments of a week. The app searches and sorts them into tabs.

use super::shell::{Reply, deploy, reply, row};
use crate::{App, now};
use axum::extract::State;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn history(State(app): State<Arc<App>>) -> Reply {
    let since = now() - 7 * 86400;
    let updates = app.store.since(since)?;
    let deploys = app.store.deploys(since)?;
    let data = json!({
        "updates": updates.iter().map(row).collect::<Vec<_>>(),
        "deploys": deploys.iter().map(deploy).collect::<Vec<_>>(),
    });
    reply(&app, data)
}
