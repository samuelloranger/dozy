//! Finishing or undoing a change that a dead process left half done.

use super::apply::Change;
use super::compose::{remember, switch_update, up_and_running};
use crate::docker::Container;
use crate::i18n::s;
use super::journal;
use crate::store::{Actor, NewDecision, Update, action};
use crate::{App, notify, now};
use anyhow::{Result, anyhow};

/// An update left half done by a process that died. The caller holds the lock. In order: the new
/// image already runs; or it can be started; or the previous one is put back. A container that
/// exists with the right image but never started does not count.
pub async fn recover(app: &App, u: &Update, current: Option<&Container>) -> Result<()> {
    if up_and_running(current, &u.to_image) {
        if let Some(c) = current {
            app.store.save_service(c, now())?;
        }
        if u.to_ref.is_some() {
            app.store.clear_new_tag(&u.key)?;
        }
        return finished(app, u);
    }
    let change: Option<Change> = app.store.project_of(u.id)?.and_then(|p| serde_json::from_str(&p).ok());
    let restored = match &change {
        Some(change) => {
            let services: Vec<&str> = change.services.iter().map(String::as_str).collect();
            // The new container may only be waiting to be started: finish the job first.
            if current.is_some_and(|c| c.image_id == u.to_image) {
                let started = switch_update(&change.project, u, true, &services).await;
                let after = remember(app, &change.project.name, &services).await?;
                if started.is_ok() && up_and_running(after.get(&u.key), &u.to_image) {
                    if u.to_ref.is_some() {
                        app.store.clear_new_tag(&u.key)?;
                    }
                    return finished(app, u);
                }
            }
            let switched = switch_update(&change.project, u, false, &services).await;
            let after = remember(app, &change.project.name, &services).await?;
            match switched {
                Ok(()) if up_and_running(after.get(&u.key), &u.from_image) => Ok(()),
                Ok(()) => Err(anyhow!("{}", s().err_not_running)),
                Err(e) => Err(e),
            }
        }
        None => Err(anyhow!("{}", s().err_nothing_recorded)),
    };
    app.store.set_status(u.id, "failed", Some("interrupted"), now())?;
    if let Some(mut failed) = app.store.update(u.id)? {
        failed.verify_verdict = Some("failed".into());
        failed.verify_reason = Some("interrupted".into());
        failed.verify_evidence = vec!["state:interrupted".into()];
        failed.verify_at = Some(now());
        failed.verify_window_seconds = Some(app.config().verification_window_seconds());
        failed.verify_recommend_rollback = false;
        if let Err(e) = app.store.save_verification(&failed) {
            eprintln!("verification verdict of {}: {e:#}", failed.key);
        }
    }
    journal(app, NewDecision::new(action::APPLY_FAILED, Actor::system()).update(u.id, &u.key).reason("interrupted"));
    if let Err(e) = &restored {
        app.store.set_error(u.id, &format!("{e:#}"))?;
    }
    if let Some(u) = app.store.update(u.id)?
        && let Err(e) = notify::failure(app, &u).await
    {
        eprintln!("notification failed: {e:#}");
    }
    Ok(())
}

/// The interrupted apply went through after all: under watch, and on the record.
fn finished(app: &App, u: &Update) -> Result<()> {
    app.store.start_watch(u.id, now())?;
    journal(app, NewDecision::new(action::APPLY, Actor::system()).update(u.id, &u.key).reason("interrupted"));
    Ok(())
}
