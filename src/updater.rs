//! The only part of Dozy that changes Docker: fetch, apply, go back, restart, deploy.
//! It never edits a compose file: it moves a local tag and asks compose to recreate.

use crate::docker::{self, Container, Image, Project};
use crate::policy::{self, Candidate, Lane};
use crate::registry;
use crate::store::{NewTag, Update};
use crate::version::Version;
use crate::{App, notify, now};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// The daily run: apply what may be applied.
    Apply,
    /// Asked for from the page: record what is available, apply nothing.
    Check,
    /// Command line preview: record nothing.
    DryRun,
}

pub fn lane(app: &App, c: &Container) -> Lane {
    if c.opted_out {
        return Lane::Never;
    }
    app.config.services.get(&c.key()).and_then(|s| s.lane).unwrap_or(app.config.default_lane)
}

pub fn stateful(app: &App, key: &str) -> bool {
    app.config.services.get(key).is_some_and(|s| s.backup.is_some())
}

/// How long a new image waits before Dozy applies it by itself.
fn min_age(app: &App, key: &str) -> i64 {
    let text = app.config.services.get(key).and_then(|s| s.min_age.as_ref()).unwrap_or(&app.config.min_age);
    crate::config::duration(text).map_or(0, |d| d.as_secs() as i64)
}

/// A non-empty dump for this service, younger than `backup_max_age`.
fn backup_fresh(app: &App, key: &str) -> bool {
    let Some(prefix) = app.config.services.get(key).and_then(|s| s.backup.as_deref()) else { return false };
    let Some(base) = &app.config.backup_dir else { return false };
    let Ok(max_age) = crate::config::duration(&app.config.backup_max_age) else { return false };
    newest_within(&base.join(prefix), max_age)
}

fn newest_within(prefix: &Path, max_age: Duration) -> bool {
    let (Some(dir), Some(start)) = (prefix.parent(), prefix.file_name().and_then(|n| n.to_str())) else {
        return false;
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
        entry.file_name().to_str().is_some_and(|n| n.starts_with(start))
            && entry.metadata().is_ok_and(|m| {
                m.len() > 0 && m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age <= max_age)
            })
    })
}

fn hold_name(key: &str) -> String {
    let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    format!("dozy-hold-{safe}")
}

pub async fn release_hold(key: &str) {
    docker::release(&hold_name(key)).await;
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

async fn containers(app: &App) -> Result<BTreeMap<String, Container>> {
    Ok(by_key(docker::containers(&app.config.stacks_dir).await?))
}

fn stopping(app: &App) -> bool {
    app.stopping.load(Ordering::SeqCst)
}

/// Look for new images, on every service or on one.
pub async fn run(app: &App, mode: Mode, only: Option<&str>) -> Result<Vec<String>> {
    let _running = app.running.try_lock().map_err(|_| anyhow!("a check is already running"))?;
    let containers = containers(app).await?;
    if let Some(key) = only
        && !containers.contains_key(key)
    {
        bail!("no service {key}");
    }
    let deployed: HashSet<String> = app
        .config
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
        let ignored = app.config.services.get(key).is_some_and(|s| s.ignore);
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
        match check(app, c, &mut declared, mode).await {
            Ok(Some(line)) => report.push(line),
            Ok(None) => {}
            Err(e) => report.push(format!("{key}: {e:#}")),
        }
    }
    Ok(report)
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
    let old = docker::image(&c.image_id).await.context("running image")?;
    let Some((new, by_digest)) = newer_image(app, c, &old).await? else { return Ok(None) };
    if app.store.is_refused(&key, &new.id)? {
        return Ok(None);
    }
    // The same image seen again keeps its age and its summary.
    let known = app.store.pending_for(&key)?.filter(|p| p.to_image == new.id);
    let mut u = known.clone().unwrap_or_else(|| Update {
        key: key.clone(),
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
    });
    let arrow = notify::version(&u);
    if mode == Mode::DryRun {
        return Ok(Some(match policy::may_apply(&candidate(app, c, &u)) {
            Ok(()) => format!("{key} {arrow}: would be applied"),
            Err(reason) => format!("{key} {arrow}: would wait ({reason})"),
        }));
    }
    if known.is_none() {
        u.id = app.store.add_pending(&u, u.detected_at)?;
    }
    // Read the notes before touching anything: they can only make Dozy more careful.
    if u.summary.is_none() && u.notes_kind.is_none() {
        crate::enrich_one(app, &mut u).await?;
    }
    match (mode, policy::may_apply(&candidate(app, c, &u))) {
        (Mode::Apply, Ok(())) => match apply(app, u.id).await {
            Ok(()) => Ok(Some(format!("{key} {arrow}: applied"))),
            Err(e) => Ok(Some(format!("{key} {arrow}: not applied, {e:#}"))),
        },
        (_, verdict) => {
            let reason = verdict.err().unwrap_or("found on request");
            app.store.set_status(u.id, "pending", Some(reason), now())?;
            Ok(Some(format!("{key} {arrow}: waiting ({reason})")))
        }
    }
}

fn candidate<'a>(app: &App, c: &Container, u: &'a Update) -> Candidate<'a> {
    let key = c.key();
    Candidate {
        floor: lane(app, c),
        from_version: u.from_version.as_deref(),
        to_version: u.to_version.as_deref(),
        risk: u.risk.as_deref(),
        summary_failed: u.brain_error.is_some(),
        stateful: stateful(app, &key),
        backup_fresh: backup_fresh(app, &key),
        mature: now() - u.detected_at >= min_age(app, &key),
    }
}

/// Containers that live in another container's network must be recreated with it.
fn with_dependents<'a>(containers: &'a BTreeMap<String, Container>, owner: &'a Container) -> Vec<&'a str> {
    let shared = format!("container:{}", owner.id);
    let mut services = vec![owner.service.as_str()];
    services.extend(
        containers
            .values()
            .filter(|c| c.project == owner.project && c.network_mode == shared)
            .map(|c| c.service.as_str()),
    );
    services
}

/// Points the tag at `image` and recreates the service. Never pulls, never touches dependencies.
async fn switch(project: &Project, image: &str, reference: &str, services: &[&str]) -> Result<()> {
    docker::tag(image, reference).await?;
    let mut args = vec!["up", "-d", "--no-deps", "--pull", "never"];
    args.extend(services);
    project.compose(&args).await.map(drop)
}

async fn remember(app: &App, project: &str, services: &[&str]) -> Result<BTreeMap<String, Container>> {
    let containers = containers(app).await?;
    for service in services {
        if let Some(c) = containers.get(&format!("{project}/{service}")) {
            app.store.save_service(c, now())?;
        }
    }
    Ok(containers)
}

/// What a change is about to touch, written down before touching it.
#[derive(Serialize, Deserialize)]
struct Change {
    project: Project,
    services: Vec<String>,
}

/// `compose` can report an error although the service runs the new image: look before judging.
fn landed(c: Option<&Container>, image: &str, compose_succeeded: bool) -> bool {
    c.is_some_and(|c| c.image_id == image && (compose_succeeded || matches!(c.state.as_str(), "running" | "restarting")))
}

/// Everything that must be true to apply, checked without changing anything.
pub async fn preflight(app: &App, id: i64) -> Result<(Update, BTreeMap<String, Container>)> {
    if stopping(app) {
        bail!("shutting down");
    }
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("not waiting"))?;
    if !matches!(u.status.as_str(), "pending" | "held") {
        bail!("not waiting");
    }
    let containers = containers(app).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("changed since"))?;
    if c.image_id != u.from_image || c.image_ref != u.image_ref {
        bail!("changed since");
    }
    if lane(app, c) == Lane::Never {
        bail!("excluded");
    }
    if stateful(app, &u.key) && !backup_fresh(app, &u.key) {
        bail!("no fresh backup");
    }
    Ok((u, containers))
}

/// Applies an update that is waiting, then puts it under watch. A refusal is kept on the update.
pub async fn apply(app: &App, id: i64) -> Result<()> {
    let result = apply_inner(app, id).await;
    if let Err(e) = &result {
        app.store.set_error(id, &format!("{e:#}"))?;
    }
    result
}

async fn apply_inner(app: &App, id: i64) -> Result<()> {
    let _lock = lock(&app.config.data_dir).await?;
    let (u, containers) = preflight(app, id).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("changed since"))?;
    if docker::image(&u.to_image).await.is_err() {
        docker::pull(u.target_digest.as_deref().context("the image is gone and its digest unknown")?).await?;
    }
    docker::hold(&hold_name(&u.key), &u.from_image).await.context("keeping the previous image")?;

    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    let change = Change { project: project.clone(), services: services.iter().map(|s| s.to_string()).collect() };
    app.store.start_applying(id, &serde_json::to_string(&change)?, now())?;
    let switched = switch(&project, &u.to_image, &u.image_ref, &services).await;
    let after = remember(app, &project.name, &services).await;
    if !landed(after.as_ref().ok().and_then(|a| a.get(&u.key)), &u.to_image, switched.is_ok()) {
        let cause = switched.err().map_or("the service did not come up with the new image".to_string(), |e| format!("{e:#}"));
        if let Err(back) = switch(&project, &u.from_image, &u.image_ref, &services).await {
            eprintln!("restoring {}: {back:#}", u.key);
        }
        remember(app, &project.name, &services).await?;
        app.store.set_status(id, "failed", Some("apply failed"), now())?;
        if let Some(u) = app.store.update(id)?
            && let Err(e) = notify::failure(app, &u).await
        {
            eprintln!("notification failed: {e:#}");
        }
        bail!(cause);
    }
    if let Err(e) = switched {
        eprintln!("{}: compose reported an error but the new image runs: {e:#}", u.key);
    }
    app.store.start_watch(id, now())
}

fn up_and_running(c: Option<&Container>, image: &str) -> bool {
    c.is_some_and(|c| c.image_id == image && matches!(c.state.as_str(), "running" | "restarting"))
}

/// An update left half done by a process that died. The caller holds the lock. In order: the new
/// image already runs; or it can be started; or the previous one is put back. A container that
/// exists with the right image but never started does not count.
pub async fn recover(app: &App, u: &Update, current: Option<&Container>) -> Result<()> {
    if up_and_running(current, &u.to_image) {
        if let Some(c) = current {
            app.store.save_service(c, now())?;
        }
        return app.store.start_watch(u.id, now());
    }
    let change: Option<Change> = app.store.project_of(u.id)?.and_then(|p| serde_json::from_str(&p).ok());
    let restored = match &change {
        Some(change) => {
            let services: Vec<&str> = change.services.iter().map(String::as_str).collect();
            // The new container may only be waiting to be started: finish the job first.
            if current.is_some_and(|c| c.image_id == u.to_image) {
                let started = switch(&change.project, &u.to_image, &u.image_ref, &services).await;
                let after = remember(app, &change.project.name, &services).await?;
                if started.is_ok() && up_and_running(after.get(&u.key), &u.to_image) {
                    return app.store.start_watch(u.id, now());
                }
            }
            let switched = switch(&change.project, &u.from_image, &u.image_ref, &services).await;
            let after = remember(app, &change.project.name, &services).await?;
            match switched {
                Ok(()) if up_and_running(after.get(&u.key), &u.from_image) => Ok(()),
                Ok(()) => Err(anyhow!("the service is not running")),
                Err(e) => Err(e),
            }
        }
        None => Err(anyhow!("nothing recorded about this service")),
    };
    app.store.set_status(u.id, "failed", Some("interrupted"), now())?;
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

/// Puts the previous image back and never proposes the faulty one again.
pub async fn rollback(app: &App, id: i64, reason: &str) -> Result<()> {
    let _lock = lock(&app.config.data_dir).await?;
    let result = rollback_locked(app, id, reason).await;
    if let Err(e) = &result {
        app.store.set_error(id, &format!("{e:#}"))?;
    }
    result
}

/// For the observer, which already holds the lock.
pub async fn rollback_locked(app: &App, id: i64, reason: &str) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("no update {id}"))?;
    if !matches!(u.status.as_str(), "watching" | "failed" | "ok" | "untested" | "stopped") {
        bail!("update {id} cannot be rolled back (it is {})", u.status);
    }
    let containers = containers(app).await?;
    let c = containers.get(&u.key).ok_or_else(|| anyhow!("{} has no container", u.key))?;
    if c.image_id != u.to_image {
        bail!("{} no longer runs that image", u.key);
    }
    docker::image(&u.from_image).await.context("the previous image is gone")?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    switch(&project, &u.from_image, &u.image_ref, &services).await?;
    remember(app, &project.name, &services).await?;
    app.store.set_status(id, "rolled_back", Some(reason), now())?;
    release_hold(&u.key).await;
    Ok(())
}

/// `docker compose restart`, then whatever lives in that container's network.
pub async fn restart(app: &App, key: &str) -> Result<()> {
    if stopping(app) {
        bail!("shutting down");
    }
    let _lock = lock(&app.config.data_dir).await?;
    let containers = containers(app).await?;
    let c = containers.get(key).ok_or_else(|| anyhow!("no service {key}"))?;
    let project = Project::from(c);
    let services = with_dependents(&containers, c);
    project.compose(&["restart", services[0]]).await?;
    if services.len() > 1 {
        let mut args = vec!["restart"];
        args.extend(&services[1..]);
        project.compose(&args).await?;
    }
    remember(app, &project.name, &services).await.map(drop)
}

pub fn set_held(app: &App, id: i64, held: bool) -> Result<()> {
    let u = app.store.update(id)?.ok_or_else(|| anyhow!("no update {id}"))?;
    let (from, to) = if held { ("pending", "held") } else { ("held", "pending") };
    if u.status != from {
        bail!("update {id} is {}", u.status);
    }
    app.store.set_status(id, to, u.reason.as_deref(), now())
}

/// Up and healthy, or a one-shot job that ended well (whatever its healthcheck label says since).
fn settled(c: &Container) -> bool {
    if c.one_shot && c.state == "exited" {
        return c.exit_code == 0;
    }
    c.state == "running" && matches!(c.health.as_str(), "healthy" | "")
}

/// A webhook: pull the declared services of one project, start them, and keep the outcome.
pub async fn deploy(app: &App, name: &str) -> Result<String> {
    let row = app.store.deploy_started(name, now())?;
    let outcome = deploy_inner(app, name).await;
    match &outcome {
        Ok(state) if state == "no change" => app.store.deploy_finished(row, "unchanged", "", now())?,
        Ok(_) => app.store.deploy_finished(row, "ok", "", now())?,
        Err(e) => app.store.deploy_finished(row, "failed", &format!("{e:#}"), now())?,
    }
    outcome
}

async fn deploy_inner(app: &App, name: &str) -> Result<String> {
    let hook = app.config.webhooks.iter().find(|w| w.name == name).ok_or_else(|| anyhow!("unknown webhook"))?;
    let held = lock(&app.config.data_dir).await?;
    if stopping(app) {
        bail!("shutting down");
    }
    let before = containers(app).await?;
    let project = before
        .values()
        .find(|c| c.project == hook.project)
        .map(Project::from)
        .unwrap_or_else(|| Project {
            name: hook.project.clone(),
            working_dir: app.config.stacks_dir.join(&hook.project).display().to_string(),
            config_files: Vec::new(),
        });
    let services: Vec<&str> = hook.services.iter().map(String::as_str).collect();
    let mut pull = vec!["pull", "-q"];
    pull.extend(&services);
    project.compose(&pull).await?;
    // With dependencies, so that one-shot migrations run first.
    let mut up = vec!["up", "-d"];
    up.extend(&services);
    project.compose(&up).await?;
    drop(held); // the observer records what changed while we wait for health

    let keys: Vec<String> = services.iter().map(|s| format!("{}/{s}", hook.project)).collect();
    let mut after = BTreeMap::new();
    for _ in 0..60 {
        after = containers(app).await?;
        if keys.iter().all(|k| after.get(k).is_some_and(settled)) {
            let changed = keys.iter().any(|k| before.get(k).map(|c| &c.image_id) != after.get(k).map(|c| &c.image_id));
            return Ok(if changed { "deployed".into() } else { "no change".into() });
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let sick: Vec<&str> = keys
        .iter()
        .filter(|k| !after.get(*k).is_some_and(settled))
        .map(String::as_str)
        .collect();
    bail!("not healthy after 3 minutes: {}", if sick.is_empty() { keys.join(", ") } else { sick.join(", ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_counts_only_when_recent_and_not_empty() {
        let dir = std::env::temp_dir().join(format!("dozy-backup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hour = Duration::from_secs(3600);
        std::fs::write(dir.join("shop_2026.dump"), "").unwrap();
        assert!(!newest_within(&dir.join("shop_"), hour));
        std::fs::write(dir.join("shop_2027.dump"), "data").unwrap();
        assert!(newest_within(&dir.join("shop_"), hour));
        assert!(!newest_within(&dir.join("shop_"), Duration::ZERO));
        assert!(!newest_within(&dir.join("other_"), hour));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn network_dependents_follow_their_owner() {
        let c = |service: &str, id: &str, network: &str| {
            (format!("p/{service}"), Container {
                project: "p".into(), service: service.into(), id: id.into(), network_mode: network.into(),
                ..Default::default()
            })
        };
        let all = BTreeMap::from([c("vpn", "v1", "bridge"), c("client", "c1", "container:v1"), c("other", "o1", "bridge")]);
        assert_eq!(with_dependents(&all, &all["p/vpn"]), ["vpn", "client"]);
        assert_eq!(with_dependents(&all, &all["p/client"]), ["client"]);
    }

    #[test]
    fn a_finished_job_counts_as_deployed() {
        let c = |state: &str, health: &str, exit: i64, one_shot: bool| Container {
            state: state.into(), health: health.into(), exit_code: exit, one_shot, ..Default::default()
        };
        assert!(settled(&c("exited", "unhealthy", 0, true)));
        assert!(!settled(&c("exited", "unhealthy", 1, true)));
        assert!(!settled(&c("running", "starting", 0, false)));
        assert!(settled(&c("running", "healthy", 0, false)));
        assert!(!settled(&c("exited", "", 0, false)));
    }

    #[test]
    fn a_compose_error_is_judged_on_what_runs() {
        let c = |image: &str, state: &str| Container { image_id: image.into(), state: state.into(), ..Default::default() };
        assert!(landed(Some(&c("new", "running")), "new", false));
        assert!(!landed(Some(&c("new", "created")), "new", false));
        assert!(landed(Some(&c("new", "exited")), "new", true));
        assert!(!landed(Some(&c("old", "running")), "new", true));
        assert!(!landed(None, "new", true));
    }
}
