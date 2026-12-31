//! Looking for new images, and deciding what to do with each one.

use super::apply::apply;
use super::rules::{candidate, lane};
use super::{containers, journal, stopping};
use crate::docker::{self, Container, Image, Project};
use crate::i18n::{fill, s};
use crate::policy::{self, Lane};
use crate::store::{Actor, NewDecision, NewTag, Update, action};
use crate::version::Version;
use crate::{App, notify, now, registry};
use anyhow::{Context, Result, anyhow, bail};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// The daily run: apply what may be applied.
    Apply,
    /// Asked for from the page: record what is available, apply nothing.
    Check,
    /// Command line preview: record nothing.
    DryRun,
}

/// Look for new images, on every service or on one.
pub async fn run(app: &App, mode: Mode, only: Option<&str>) -> Result<Vec<String>> {
    let _running = app.running.try_lock().map_err(|_| anyhow!("{}", s().err_check_running))?;
    // What the clock ended is proposed again before looking for anything new.
    // A dry run records nothing, expiries included.
    if mode != Mode::DryRun {
        super::expire_deferrals(app)?;
    }
    if mode != Mode::DryRun
        && let Err(e) = crate::sources::revalidate(app, only, true).await
    {
        eprintln!("sources: {e:#}");
    }
    let containers = containers(app).await?;
    if let Some(key) = only
        && !containers.contains_key(key)
    {
        bail!("{}", fill(s().err_no_service, &[("key", key.to_string())]));
    }
    let deployed: HashSet<String> = app
        .config()
        .webhooks
        .iter()
        .flat_map(|w| w.services.iter().map(move |s| format!("{}/{s}", w.project)))
        .collect();
    let watched: HashSet<String> = app.store.watching()?.into_iter().map(|u| u.key).collect();
    let mut declared: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut report = Vec::new();

    for (key, c) in &containers {
        if stopping(app) {
            break;
        }
        let ignored = app.config().services.get(key).is_some_and(|s| s.ignore);
        // Pinned by digest, or started from a bare image id: nothing can move.
        let pinned = c.image_ref.contains('@') || c.image_ref.starts_with("sha256:");
        if only.is_some_and(|k| k != key) || c.state != "running" || ignored || pinned || deployed.contains(key) {
            continue;
        }
        if mode != Mode::DryRun
            && let Err(e) = look_for_newer_tag(app, c).await
        {
            eprintln!("tags of {key}: {e:#}");
        }
        if lane(app, c) == Lane::Never || watched.contains(key) {
            continue;
        }
        // Pinned until its date (#6): nothing is proposed or applied, and the
        // lane underneath is untouched for when the pin lapses.
        if super::pinned(app, key)?.is_some() {
            continue;
        }
        match check(app, c, &mut declared, mode).await {
            Ok(Some(line)) => report.push(line),
            Ok(None) => {}
            Err(e) => report.push(format!("{key}: {e:#}")),
        }
    }
    catch_up(app, &containers, mode, only, &mut report).await;
    Ok(report)
}

/// Services deployed by webhook are left to it, except when a call was missed: the registry has
/// a newer image than what runs.
async fn catch_up(
    app: &App,
    containers: &BTreeMap<String, Container>,
    mode: Mode,
    only: Option<&str>,
    report: &mut Vec<String>,
) {
    for hook in &app.config().webhooks {
        if stopping(app) {
            break;
        }
        let keys: Vec<String> = hook.services.iter().map(|s| format!("{}/{s}", hook.project)).collect();
        if only.is_some_and(|k| !keys.iter().any(|key| key == k)) {
            continue;
        }
        // Deploying recreates them all: one service the owner excluded — or
        // pinned until a date — holds back the whole hook.
        if keys.iter().any(|k| containers.get(k).is_some_and(|c| lane(app, c) == Lane::Never)) {
            continue;
        }
        if keys.iter().any(|k| super::pinned(app, k).ok().flatten().is_some()) {
            continue;
        }
        let mut newer = false;
        for c in keys.iter().filter_map(|k| containers.get(k)) {
            match missed(app, c).await {
                Ok(found) => newer |= found,
                Err(e) => report.push(format!("{}: {e:#}", c.key())),
            }
        }
        if !newer {
            continue;
        }
        if mode != Mode::Apply {
            report.push(fill(s().err_webhook_waits, &[("name", hook.name.clone())]));
            continue;
        }
        let outcome = super::deploy(app, &hook.name, Actor::system()).await;
        report.push(fill(s().err_webhook_caught_up, &[("name", hook.name.clone()), ("outcome", format!("{outcome:?}"))]));
        if let Err(e) = notify::deployed(app, &hook.name, &outcome).await {
            eprintln!("notification failed: {e:#}");
        }
    }
}

/// A newer image behind the running tag, one the owner has not already rolled back.
async fn missed(app: &App, c: &Container) -> Result<bool> {
    if c.image_ref.contains('@') || c.image_ref.starts_with("sha256:") {
        return Ok(false);
    }
    let old = docker::image(&c.image_id).await.context(s().err_running_image)?;
    if old.digests.is_empty() {
        return Ok(false); // built on this machine
    }
    let Some((new, _)) = newer_image(app, c, &old).await? else { return Ok(false) };
    Ok(!app.store.is_refused(&c.key(), &new.id)?)
}

/// A version written in the compose file never moves by itself: say when a newer one exists.
async fn look_for_newer_tag(app: &App, c: &Container) -> Result<()> {
    let Some(reference) = registry::parse(&c.image_ref) else { return Ok(()) };
    if Version::parse(&reference.tag).is_none_or(|v| v.numbers.len() < 2) {
        return Ok(());
    }
    // Images made on this machine have no registry to ask.
    if docker::image(&c.image_id).await?.digests.is_empty() {
        return Ok(());
    }
    let tags = registry::tags(&app.http, &reference).await?;
    match registry::newer_tag(&reference.tag, &tags) {
        Some(latest) => {
            app.store.set_new_tag(&NewTag { key: c.key(), current: reference.tag, latest }, now())
        }
        None => app.store.clear_new_tag(&c.key()),
    }
}

/// The new image behind the tag, or `None` when it already runs. The registry is asked first;
/// the image is only downloaded, by digest, when it differs, so no local tag moves.
async fn newer_image(app: &App, c: &Container, old: &Image) -> Result<Option<(Image, String)>> {
    let asked = match registry::parse(&c.image_ref) {
        Some(reference) => match registry::digest(&app.http, &reference).await {
            Ok(digest) => Some((reference, digest)),
            Err(e) => {
                eprintln!("{}: asking the registry failed, pulling instead ({e:#})", c.key());
                None
            }
        },
        None => None,
    };
    let (new, by_digest) = match asked {
        Some((reference, digest)) => {
            if c.image_id == digest || old.digests.iter().any(|d| d.ends_with(&digest)) {
                return Ok(None);
            }
            let by_digest = format!("{}@{digest}", reference.name);
            docker::pull(&by_digest).await?;
            (docker::image(&by_digest).await?, by_digest)
        }
        None => {
            docker::pull(&c.image_ref).await?;
            let new = docker::image(&c.image_ref).await?;
            if new.id == c.image_id {
                return Ok(None);
            }
            // The pull moved the tag: put it back so a manual `compose up` changes nothing.
            docker::tag(&c.image_id, &c.image_ref).await.context("restoring the tag")?;
            let digest = new.digests.first().cloned().unwrap_or_default();
            (new, digest)
        }
    };
    Ok((new.id != c.image_id).then_some((new, by_digest)))
}

async fn check(
    app: &App,
    c: &Container,
    declared: &mut HashMap<String, HashMap<String, String>>,
    mode: Mode,
) -> Result<Option<String>> {
    let key = c.key();
    if !declared.contains_key(&c.project) {
        let images = Project::from(c).declared_images().await?;
        declared.insert(c.project.clone(), images);
    }
    let Some(declared_image) = declared.get(&c.project).and_then(|s| s.get(&c.service)) else {
        return Ok(None); // built on this machine, or no longer declared
    };
    if declared_image != &c.image_ref {
        // Someone edited the compose file and has not applied it: not ours to do.
        return Ok(Some(format!("{key}: compose file changed, left alone")));
    }
    let mut old = docker::image(&c.image_id).await.context(s().err_running_image)?;
    let Some((mut new, by_digest)) = newer_image(app, c, &old).await? else { return Ok(None) };
    if app.store.is_refused(&key, &new.id)? {
        return Ok(None);
    }
    // Snoozed for this exact image: it reappears on its own at expiry, and
    // checking again must not resurrect it early as a duplicate proposal.
    if app.store.snoozed_for(&key, &new.id)?.is_some() {
        return Ok(None);
    }
    let known = app.store.pending_for(&key)?.filter(|p| p.to_image == new.id);
    let is_new = known.is_none();
    if known.as_ref().is_none_or(|p| p.from_version.is_none() || p.to_version.is_none()) {
        super::fill_version(app, &c.image_ref, &mut old).await;
        super::fill_version(app, &c.image_ref, &mut new).await;
    }
    // The same image seen again keeps its age and its summary; a version filled in later
    // replaces an earlier empty reading so the notes can be found.
    let mut u = match known {
        Some(mut pending) => {
            if pending.from_version != old.version
                || pending.to_version != new.version
                || pending.from_revision != old.revision
                || pending.to_revision != new.revision
            {
                pending.from_version = old.version;
                pending.to_version = new.version;
                pending.from_revision = old.revision;
                pending.to_revision = new.revision;
                if app.store.save_versions(&pending)? {
                    pending.notes_url = None;
                    pending.notes_kind = None;
                    pending.summary = None;
                    pending.risk = None;
                    pending.breaking.clear();
                    pending.risk_score = None;
                    pending.risk_level = None;
                    pending.risk_reasons.clear();
                    pending.risk_findings.clear();
                    pending.brain_error = None;
                    pending.attempts = 0;
                }
            }
            pending
        }
        None => found(c, old, new, by_digest),
    };
    let arrow = notify::version(&u);
    if mode == Mode::DryRun {
        let mut judged = candidate(app, c, &u);
        // A dry run reads no notes: it cannot call them unknown.
        if u.risk_level.is_none() {
            judged.unknown_risk = policy::UnknownRisk::Never;
        }
        return Ok(Some(match policy::may_apply(&judged) {
            Ok(()) => format!("{key} {arrow}: would be applied"),
            Err(reason) => format!("{key} {arrow}: would wait ({reason})"),
        }));
    }
    if is_new {
        u.id = app.store.add_pending(&u, u.detected_at)?;
    }
    decide(app, c, u, &arrow, mode).await
}

/// The record of an image seen for the first time.
fn found(c: &Container, old: Image, new: Image, by_digest: String) -> Update {
    Update {
        key: c.key(),
        image_ref: c.image_ref.clone(),
        from_image: c.image_id.clone(),
        to_image: new.id.clone(),
        from_version: old.version,
        to_version: new.version,
        from_revision: old.revision,
        to_revision: new.revision,
        source: new.source,
        target_digest: Some(by_digest),
        detected_at: now(),
        ..Default::default()
    }
}

/// Applies a new update when allowed, otherwise writes down why it waits.
async fn decide(app: &App, c: &Container, mut u: Update, arrow: &str, mode: Mode) -> Result<Option<String>> {
    let key = c.key();
    // Read the notes before touching anything: they can only make Dozy more careful.
    if u.risk_level.is_none() || (u.summary.is_none() && u.notes_kind.is_none()) {
        crate::enrich::enrich_one(app, &mut u).await?;
    }
    match (mode, policy::may_apply(&candidate(app, c, &u))) {
        (Mode::Apply, Ok(())) => match apply(app, u.id, Actor::auto()).await {
            Ok(()) => Ok(Some(format!("{key} {arrow}: applied"))),
            Err(e) => Ok(Some(format!("{key} {arrow}: not applied, {e:#}"))),
        },
        (_, verdict) => {
            let reason = verdict.err().unwrap_or("found on request");
            if !app.store.keep_waiting(u.id, reason, now())? {
                return Ok(None); // skipped or snoozed meanwhile
            }
            // Journal the wait once per change, not on every check: the brain
            // holding for breaking changes is its decision, the rest is policy.
            if u.status != "pending" || u.reason.as_deref() != Some(reason) {
                let actor = if matches!(reason, "breaking changes" | "no summary") { Actor::brain() } else { Actor::system() };
                journal(app, NewDecision::new(action::WAIT, actor).update(u.id, &key).reason(reason));
            }
            Ok(Some(format!("{key} {arrow}: waiting ({reason})")))
        }
    }
}
