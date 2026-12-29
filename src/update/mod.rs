//! The only part of Dozy that changes Docker: fetch, apply, go back, restart, deploy.
//! It moves local tags and asks compose to recreate; a written tag is only changed when the
//! owner asks for it from the service page, by editing that one value in the compose file.

mod apply;
mod backup;
mod bump;
mod check;
mod compose;
mod deploy;
mod edit;
mod manual;
mod recover;
mod rules;

pub use apply::{apply, preflight};
pub use backup::back_up_and_apply;
pub use bump::bump;
pub use check::{Mode, run};
pub use compose::release_hold;
pub use deploy::deploy;
pub use manual::{restart, rollback, rollback_locked, set_held};
pub use recover::recover;
pub use rules::{backup_fresh, lane, stateful};

use crate::App;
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

async fn containers(app: &App) -> Result<BTreeMap<String, Container>> {
    Ok(by_key(docker::containers(&app.config().stacks_dir).await?))
}

fn stopping(app: &App) -> bool {
    app.stopping.load(Ordering::SeqCst)
}
