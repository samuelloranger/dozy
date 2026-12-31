//! The only part of Dozy that changes Docker: fetch, apply, go back, restart, deploy.
//! It moves local tags and asks compose to recreate; a written tag is only changed when the
//! owner asks for it from the service page, by editing that one value in the compose file.

mod apply;
mod backup;
mod bump;
mod check;
mod compose;
mod defer;
mod deploy;
mod edit;
mod manual;
pub mod planner;
mod recover;
mod rules;

pub use apply::{apply, apply_in_batch, force, not_applied, preflight, waiting};
pub use backup::{back_up_and_apply, back_up_and_force};
pub use bump::bump;
pub use check::{Mode, run};
pub use compose::release_hold;
pub use defer::{
    PIN_MAX_DAYS, PIN_REMIND_WITHIN, SNOOZE_DAYS, date_of, expire_deferrals, pin, pinned, remind_expiring_pins, skip,
    snooze, unpin, unskip, unsnooze,
};
pub use deploy::deploy;
pub use manual::{can_roll_back, restart, rollback, rollback_locked, set_held};
pub use recover::recover;
pub use rules::{backup_fresh, guards, lane, maturing_seconds, stateful};

use crate::App;
use crate::store::NewDecision;
use crate::docker::{self, Container};
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;

/// Held while observing or changing, across processes (the service and the command line).
pub struct Lock(#[allow(dead_code)] std::fs::File);

pub async fn lock(data_dir: &Path) -> Result<Lock> {
    let path = data_dir.join("dozy.lock");
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::options().create(true).truncate(false).write(true).open(&path)?;
        file.lock()?;
        Ok(Lock(file))
    })
    .await?
}

/// Writes one audit entry. Best-effort: the Docker change already landed, so a
/// failed journal write is logged, never used to undo it.
pub(crate) fn journal(app: &App, entry: NewDecision) {
    if let Err(e) = app.store.record_decision(&entry) {
        eprintln!("decisions audit: {e:#}");
    }
}

fn by_key(containers: Vec<Container>) -> BTreeMap<String, Container> {
    let mut map = BTreeMap::new();
    let mut containers = containers;
    containers.sort_by(|a, b| a.name.cmp(&b.name));
    for c in containers {
        map.entry(c.key()).or_insert(c);
    }
    map
}

async fn project_containers(project: &str) -> Result<BTreeMap<String, Container>> {
    Ok(by_key(docker::project_containers(project).await?))
}

pub async fn containers(app: &App) -> Result<BTreeMap<String, Container>> {
    Ok(by_key(docker::containers(&app.config().stacks_dir).await?))
}

fn stopping(app: &App) -> bool {
    app.stopping.load(Ordering::SeqCst)
}
