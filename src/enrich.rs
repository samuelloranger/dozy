//! Release notes and their summary, for one update or for those still waiting.

use crate::config::Backend;
use crate::store::Update;
use crate::{App, brain, notes, notify};
use anyhow::Result;

/// Notes and summary of one update. Saved at each step; failures are retried later.
pub async fn enrich_one(app: &App, u: &mut Update) -> Result<()> {
    let token = app.config.github.token.read().unwrap_or_else(|e| {
        eprintln!("GitHub token: {e:#}");
        None
    });
    let configured = app.config.services.get(&u.key).and_then(|s| s.notes.clone());
    u.attempts += 1;
    if let Some(version) = notes::rebuild(u.from_version.as_deref(), u.to_version.as_deref()) {
        u.notes_kind = Some("rebuild".into());
        u.summary = Some(format!(
            "Reconstruction de l’image : l’application reste en {version}, seul l’emballage change."
        ));
        u.risk = Some("none".into());
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    }
    // A local build's label describes its base image: those notes would be another project's.
    if configured.is_none() && app.store.source(&u.key)?.is_some_and(|s| s.kind == "local") {
        u.notes_kind = Some("none".into());
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    }
    let found = match notes::fetch(&app.http, token.as_deref(), configured.as_deref(), u).await {
        Ok(found) => found,
        Err(e) => {
            u.brain_error = Some(format!("notes: {e:#}"));
            return app.store.save_enrichment(u, u.attempts >= 3);
        }
    };
    let Some(found) = found else {
        u.notes_kind = Some("none".into());
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    };
    u.notes_kind = Some(found.kind.into());
    u.notes_url = Some(found.url);
    u.brain_error = None;
    if app.brain.backend == Backend::None {
        return app.store.save_enrichment(u, true);
    }
    let request = brain::Request {
        service: notify::name(&u.key),
        from: u.from_version.as_deref().unwrap_or("?"),
        to: u.to_version.as_deref().unwrap_or("?"),
        notes: &found.text,
    };
    let language = &app.config.language;
    let _one = app.summarizing.lock().await;
    match brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, language, &request).await {
        Ok(a) => {
            u.summary = Some(a.summary);
            u.risk = Some(a.risk);
            u.breaking = a.breaking;
            app.store.save_enrichment(u, true)
        }
        Err(e) => {
            eprintln!("summarizer: {e:#}");
            u.brain_error = Some(format!("{e:#}"));
            app.store.save_enrichment(u, u.attempts >= 3)
        }
    }
}

pub async fn enrich_pending(app: &App) -> Result<()> {
    for mut u in app.store.to_enrich(5)? {
        enrich_one(app, &mut u).await?;
    }
    Ok(())
}
