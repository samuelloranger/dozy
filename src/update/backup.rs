//! "Back up, then apply": for a service with data whose last dump is too old.

use super::apply::{apply, waiting};
use super::backup_fresh;
use crate::i18n::{fill, s};
use crate::store::Actor;
use crate::{App, notify};
use anyhow::{Context, Result, anyhow, bail};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

/// Runs in the background. A second request for the same update does nothing.
pub fn back_up_and_apply(app: Arc<App>, id: i64, actor: Actor) { back_up_and_force(app, id, actor, None) }

/// Backup first, then the signed force decision. The backup guard itself is
/// never overridden: without a fresh dump the apply does not happen.
pub fn back_up_and_force(app: Arc<App>, id: i64, actor: Actor, force_reason: Option<Option<String>>) {
    if !app.backing_up.lock().unwrap_or_else(|p| p.into_inner()).insert(id) {
        return;
    }
    tokio::spawn(async move {
        if let Err(e) = back_up_then_apply(&app, id, actor, force_reason).await {
            eprintln!("back up and apply {id}: {e:#}");
        }
        app.backing_up.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
    });
}

async fn back_up_then_apply(app: &App, id: i64, actor: Actor, force_reason: Option<Option<String>>) -> Result<()> {
    // Nothing is backed up for an update that would be refused anyway.
    let (u, _) = match waiting(app, id).await {
        Ok(found) => found,
        Err(e) => {
            super::not_applied(app, id, actor, &e)?;
            return Err(e);
        }
    };
    // One backup at a time: whoever waited may find the dump already made.
    let _one = app.backup_run.lock().await;
    if !backup_fresh(app, &u.key) {
        let config = app.config();
        let Some(command) = config.backup_command.as_deref() else {
            let e = anyhow!("{}", s().err_no_backup_command);
            super::not_applied(app, id, actor, &e)?;
            return Err(e);
        };
        if let Err(e) = take_backup(command, Duration::from_secs(1800)).await {
            // The job may cover many services: what counts is the dump of this one.
            if !backup_fresh(app, &u.key) {
                super::not_applied(app, id, actor, &anyhow!("backup failed"))?;
                return Err(e);
            }
            eprintln!("back up and apply {id}: {e:#}");
            if let Err(e) = notify::backup_incomplete(app, &u).await {
                eprintln!("notification failed: {e:#}");
            }
        }
    }
    // Checks everything again, the age of the dump included.
    match force_reason {
        Some(reason) => super::force(app, id, actor, reason).await,
        None => apply(app, id, actor).await,
    }
}

/// The owner's backup job. Its output goes to the journal only when it fails.
async fn take_backup(command: &[String], limit: Duration) -> Result<()> {
    let [program, args @ ..] = command else { bail!("{}", s().err_backup_command_empty) };
    let child = tokio::process::Command::new(program).args(args).stdin(Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(limit, child).await.context(s().err_backup_timeout)??;
    if !out.status.success() {
        let all = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&all);
        let tail: Vec<&str> = text.trim().lines().rev().take(8).collect();
        bail!("{}", fill(s().err_backup_exited, &[("status", out.status.to_string()), ("output", tail.into_iter().rev().collect::<Vec<_>>().join(" / "))]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_backup_that_succeeds_counts() {
        let limit = Duration::from_secs(1);
        let command = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert!(take_backup(&command(&["true"]), limit).await.is_ok());
        assert!(take_backup(&command(&["false"]), limit).await.is_err());
        assert!(take_backup(&command(&["sleep", "5"]), limit).await.is_err());
        assert!(take_backup(&[], limit).await.is_err());
    }
}
