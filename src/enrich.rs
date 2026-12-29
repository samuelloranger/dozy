//! Release notes, their deterministic risk analysis and their summary, for
//! one update or for those still waiting. The rules run with or without a
//! summarizer; the summarizer can only raise the score (#17).

use crate::config::Backend;
use crate::i18n::{fill, s};
use crate::risk::{self, Assessment};
use crate::store::Update;
use crate::{App, brain, notes, notify, now};
use anyhow::Result;

/// Everything a reading depends on: the image, where the notes start and come
/// from, the summary language and the version of the rules.
fn cache_key(app: &App, u: &Update, configured: Option<&str>) -> String {
    let from = u.from_version.as_deref().unwrap_or(&u.from_image);
    let source = configured.or(u.source.as_deref()).unwrap_or("");
    format!("{}|{from}|{source}|{}|r{}", u.to_image, app.config().language, risk::RULES_VERSION)
}

/// Notes, risk analysis and summary of one update. Saved at each step;
/// failures are retried later.
pub async fn enrich_one(app: &App, u: &mut Update) -> Result<()> {
    let token = app.config().github.token.read().unwrap_or_else(|e| {
        eprintln!("GitHub token: {e:#}");
        None
    });
    let configured = app.config().services.get(&u.key).and_then(|s| s.notes.clone());
    u.attempts += 1;
    if let Some(version) = notes::rebuild(u.from_version.as_deref(), u.to_version.as_deref()) {
        u.notes_kind = Some("rebuild".into());
        u.summary = Some(fill(s().rebuild_summary, &[("version", version.to_string())]));
        u.risk = Some("none".into());
        u.set_risk(&Assessment::rebuild());
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    }
    // A local build's label describes its base image: those notes would be another project's.
    if configured.is_none() && app.store.source(&u.key)?.is_some_and(|s| s.kind == "local") {
        u.notes_kind = Some("none".into());
        u.set_risk(&Assessment::unknown("no_notes"));
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    }
    // Same digest seen before: reuse the reading instead of asking the notes
    // source and the summarizer again. A rules-only entry does not block a
    // summarizer configured since.
    let key = cache_key(app, u, configured.as_deref());
    if let Some(cached) = app.store.risk_cache(&key)?
        && (app.brain().backend == Backend::None || cached.summarized)
        && cached.assessment.is_some()
    {
        u.notes_kind = cached.notes_kind;
        u.notes_url = cached.notes_url;
        u.summary = cached.summary;
        u.risk = cached.risk;
        u.breaking = cached.breaking;
        if let Some(assessment) = &cached.assessment {
            u.set_risk(assessment);
        }
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    }
    let found = match notes::fetch(&app.http, token.as_deref(), configured.as_deref(), u).await {
        Ok(found) => found,
        Err(e) => {
            u.set_risk(&Assessment::unknown("notes_unavailable"));
            u.brain_error = Some(format!("notes: {e:#}"));
            return app.store.save_enrichment(u, u.attempts >= 3);
        }
    };
    let Some(found) = found else {
        u.notes_kind = Some("none".into());
        u.set_risk(&Assessment::unknown("no_notes"));
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    };
    u.notes_kind = Some(found.kind.into());
    u.notes_url = Some(found.url);
    u.brain_error = None;
    // The rules always run, summarizer or not.
    let releases: Vec<&str> = found.releases.iter().map(String::as_str).collect();
    let deterministic = risk::analyze(&releases, u.from_version.as_deref(), u.to_version.as_deref());
    // Summarized before the rules could score it: score it without paying for a second summary.
    if u.summary.is_some() && u.risk.is_some() {
        u.set_risk(&deterministic.with_ai(u.risk.as_deref(), &u.breaking));
        app.store.save_risk_cache(&key, u, true, now())?;
        return app.store.save_enrichment(u, true);
    }
    if app.brain().backend == Backend::None {
        u.set_risk(&deterministic);
        app.store.save_risk_cache(&key, u, false, now())?;
        return app.store.save_enrichment(u, true);
    }
    let request = brain::Request {
        service: notify::name(&u.key),
        from: u.from_version.as_deref().unwrap_or("?"),
        to: u.to_version.as_deref().unwrap_or("?"),
        notes: &found.text,
    };
    let language = &app.config().language;
    let _one = app.summarizing.lock().await;
    match brain::assess(&app.brain(), &app.http, &app.store, &app.config().data_dir, language, &request).await {
        Ok(a) => {
            u.summary = Some(a.summary);
            u.risk = Some(a.risk.clone());
            u.breaking = a.breaking.clone();
            // The summarizer refines upward only, never below the rules.
            u.set_risk(&deterministic.with_ai(Some(&a.risk), &a.breaking));
            app.store.save_risk_cache(&key, u, true, now())?;
            app.store.save_enrichment(u, true)
        }
        Err(e) => {
            eprintln!("summarizer: {e:#}");
            u.set_risk(&deterministic);
            u.brain_error = Some(format!("{e:#}"));
            app.store.save_risk_cache(&key, u, false, now())?;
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
