//! The smart planner at work (#18): gather the waiting updates, propose a
//! batch (`crate::planner`), and run an approved one step by step through
//! the ordinary apply path. A plan is a proposal: approving it is the same
//! approval each update would need on its own, the hard stops (auth, fresh
//! backup, lane `never`, pin) are re-checked by `apply` itself, and a
//! failed step stops the batch and leaves a rollback offer behind.

use super::compose::with_dependents;
use super::rules::{backup_fresh, lane, stateful};
use super::{apply_in_batch, containers, journal, pinned};
use crate::docker::Project;
use crate::notify;
use crate::planner::{self, Candidate, Outcome, Plan, Window};
use crate::policy::Lane;
use crate::store::{Actor, NewDecision, action};
use crate::{App, now};
use anyhow::{Context, Result, bail};
use chrono::Timelike;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, PoisonError};

/// A batch the owner approved for a maintenance window, kept in `meta`
/// until it runs or is cancelled. The approval is journaled per update
/// when it is taken; execution revalidates every step against a fresh plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scheduled {
    pub ids: Vec<i64>,
    /// When it runs (epoch seconds, local window already resolved).
    pub at: i64,
    pub actor_name: Option<String>,
}

/// What the last batch did, kept so Home can offer rollback after a failure
/// even if the page was closed while it ran.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LastOutcome {
    pub at: i64,
    pub applied: Vec<i64>,
    pub failed: Option<i64>,
    pub error: Option<String>,
    pub remaining: Vec<i64>,
    /// Steps revalidation dropped before the batch ran (a scheduled window
    /// whose plan moved on). Named apart from `remaining`, which never ran
    /// because an earlier step failed.
    #[serde(default)]
    pub dropped: Vec<i64>,
    /// The approval missed its window and expired without a recheck.
    #[serde(default)]
    pub expired: bool,
}

const SCHEDULED_KEY: &str = "planner_scheduled";
const OUTCOME_KEY: &str = "planner_last_outcome";

pub struct Proposal {
    pub plan: Plan,
    pub window: Window,
    pub scheduled: Option<Scheduled>,
    pub last_outcome: Option<LastOutcome>,
    /// The batch running right now, by update id; empty when none is.
    pub running: Vec<i64>,
}

/// Builds the current proposal from the waiting updates. Docker being
/// unreachable does not hide the page: every candidate is then excluded as
/// not running, with the reason named.
pub async fn propose(app: &App) -> Result<Proposal> {
    let config = app.config();
    let waiting = app.store.waiting()?;
    let running = containers(app).await.unwrap_or_else(|e| {
        eprintln!("planner: containers: {e:#}");
        BTreeMap::new()
    });

    // Dependency info per project, read once from Compose. A project whose
    // compose files cannot be read keeps its updates out of the batch:
    // ordering them blind would break the one promise the plan makes. Reads
    // are cached while the waiting set is unchanged — Home refetches the
    // plan on every refresh tick — and only successes are cached, so an
    // unreadable project is retried next time.
    let signature: Vec<(i64, String)> = {
        let mut signature: Vec<(i64, String)> =
            waiting.iter().map(|u| (u.id, u.key.clone())).collect();
        signature.sort();
        signature
    };
    let mut dependencies: HashMap<String, HashMap<String, Vec<String>>> = app
        .planner_deps
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&signature)
        .unwrap_or_default();
    let mut unreadable: HashSet<String> = HashSet::new();
    let mut projects: BTreeMap<String, Project> = BTreeMap::new();
    for c in running.values() {
        projects
            .entry(c.project.clone())
            .or_insert_with(|| Project::from(c));
    }
    let mut fresh: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
    for (name, project) in &projects {
        if dependencies.contains_key(name)
            || !waiting
                .iter()
                .any(|u| u.key.starts_with(&format!("{name}/")))
        {
            continue;
        }
        match project.dependencies().await {
            Ok(deps) => {
                fresh.insert(name.clone(), deps);
            }
            Err(e) => {
                eprintln!("planner: dependencies of {name}: {e:#}");
                unreadable.insert(name.clone());
            }
        }
    }
    if !fresh.is_empty() {
        app.planner_deps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .store(&signature, fresh.clone());
        dependencies.extend(fresh);
    }

    let mut candidates = Vec::new();
    for u in &waiting {
        let container = running.get(&u.key);
        let (project, service) = u.key.split_once('/').unwrap_or((u.key.as_str(), ""));
        let assessment = u.risk_assessment();
        let excluded_lane = match container {
            Some(c) => lane(app, c) == Lane::Never,
            None => {
                config
                    .services
                    .get(&u.key)
                    .and_then(|s| s.lane)
                    .unwrap_or(config.default_lane)
                    == Lane::Never
            }
        } || config.services.get(&u.key).is_some_and(|s| s.ignore);
        candidates.push(Candidate {
            id: u.id,
            key: u.key.clone(),
            status: u.status.clone(),
            scheduled: u.scheduled(),
            major: crate::policy::major_bump(u.from_version.as_deref(), u.to_version.as_deref()),
            risk_score: assessment.score,
            risk_level: assessment.level.as_str().to_string(),
            guards: super::guards(app, u)
                .iter()
                .map(|g| g.to_string())
                .collect(),
            stateful: stateful(app, &u.key),
            backup_fresh: backup_fresh(app, &u.key),
            pinned: pinned(app, &u.key)?.is_some(),
            excluded_lane,
            not_running: container
                .is_none_or(|c| c.image_id != u.from_image || c.image_ref != u.image_ref),
            dependencies_unknown: unreadable.contains(project),
            depends_on: dependencies
                .get(project)
                .and_then(|deps| deps.get(service))
                .map(|deps| deps.iter().map(|dep| format!("{project}/{dep}")).collect())
                .unwrap_or_default(),
            restarts: container
                .map(|c| {
                    with_dependents(&running, c)
                        .iter()
                        .map(|s| format!("{project}/{s}"))
                        .collect()
                })
                .unwrap_or_else(|| vec![u.key.clone()]),
            from_version: u.from_version.clone(),
            to_version: u.to_version.clone(),
        });
    }

    let plan = if config.planner_enabled {
        planner::build(
            &candidates,
            config.planner_max_batch.max(1) as usize,
            config.risk_threshold,
        )
    } else {
        Plan {
            batch: Vec::new(),
            excluded: candidates
                .iter()
                .map(|c| planner::Excluded {
                    id: c.id,
                    key: c.key.clone(),
                    reasons: vec!["planner off"],
                })
                .collect(),
        }
    };
    Ok(Proposal {
        plan,
        window: window(app)?,
        scheduled: scheduled(app)?,
        last_outcome: last_outcome(app)?,
        running: app
            .planner_running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    })
}

/// The suggested window: configured, or learned from apply/snooze times.
fn window(app: &App) -> Result<Window> {
    let config = app.config();
    let local_times = |action_name: &str| -> Result<Vec<(u32, u32)>> {
        Ok(app
            .store
            .decisions(None, Some(action_name), None, 500)?
            .iter()
            .filter_map(|d| chrono::DateTime::from_timestamp(d.created_at, 0))
            .map(|at| {
                let local = at.with_timezone(&chrono::Local);
                (local.hour(), local.minute())
            })
            .collect())
    };
    let mut applies = local_times(action::APPLY)?;
    applies.extend(local_times(action::FORCE)?);
    let snoozes = local_times(action::SNOOZE)?;
    Ok(planner::suggest_window(
        config.planner_window.as_deref(),
        &applies,
        &snoozes,
        config.update_at.as_deref(),
    ))
}

pub fn scheduled(app: &App) -> Result<Option<Scheduled>> {
    Ok(app
        .store
        .meta(SCHEDULED_KEY)?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

pub fn last_outcome(app: &App) -> Result<Option<LastOutcome>> {
    read_outcome(&app.store)
}

fn read_outcome(store: &crate::store::Store) -> Result<Option<LastOutcome>> {
    Ok(store
        .meta(OUTCOME_KEY)?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

fn persist_outcome(store: &crate::store::Store, outcome: &LastOutcome) {
    if let Ok(text) = serde_json::to_string(outcome) {
        let _ = store.set_meta(OUTCOME_KEY, &text);
    }
}

/// The owner has seen the last outcome (and dealt with its rollback
/// offers): clear it so the card stops repeating it. A batch still running
/// writes its own outcome when it finishes, replacing whatever was cleared.
pub fn dismiss_outcome(app: &App) -> Result<bool> {
    dismiss_stored_outcome(&app.store)
}

fn dismiss_stored_outcome(store: &crate::store::Store) -> Result<bool> {
    if read_outcome(store)?.is_none() {
        return Ok(false);
    }
    store.set_meta(OUTCOME_KEY, "")?;
    Ok(true)
}

/// The approved ids, checked against a fresh plan: approving a stale page
/// must not run updates the planner no longer proposes.
async fn approved_steps(app: &App, ids: &[i64]) -> Result<Vec<planner::Step>> {
    if ids.is_empty() {
        bail!("empty batch");
    }
    let proposal = propose(app).await?;
    let proposed: Vec<i64> = proposal.plan.batch.iter().map(|s| s.id).collect();
    if proposed != ids {
        bail!("plan changed");
    }
    Ok(proposal.plan.batch)
}

/// Approves the batch for a maintenance window: one decision per update,
/// journaled now, execution revalidates later. Replaces any previous
/// scheduled batch, which is journaled as cancelled per update it held.
/// Serialized with a running batch, so it never approves against a plan
/// that is halfway through applying.
pub async fn schedule(app: &App, ids: &[i64], at: i64, actor: Actor) -> Result<Scheduled> {
    let _batch = app.batching.lock().await;
    schedule_unlocked(app, ids, at, actor).await
}

async fn schedule_unlocked(app: &App, ids: &[i64], at: i64, actor: Actor) -> Result<Scheduled> {
    let steps = approved_steps(app, ids).await?;
    if at <= now() {
        bail!("window in the past");
    }
    if let Some(previous) = scheduled(app)? {
        for id in &previous.ids {
            if let Some(u) = app.store.update(*id)? {
                journal(
                    app,
                    NewDecision::new(action::PLAN, actor.clone())
                        .update(*id, &u.key)
                        .reason("batch rescheduled"),
                );
            }
        }
    }
    let entry = Scheduled {
        ids: ids.to_vec(),
        at,
        actor_name: actor.name.clone(),
    };
    app.store
        .set_meta(SCHEDULED_KEY, &serde_json::to_string(&entry)?)?;
    for step in &steps {
        journal(
            app,
            NewDecision::new(action::PLAN, actor.clone())
                .update(step.id, &step.key)
                .reason("batch approved for window"),
        );
    }
    Ok(entry)
}

/// Cancels the scheduled batch, journaled per update it held. Serialized
/// with a running batch: it answers only once it knows whether there was
/// still a scheduled batch to cancel, never a bare success while the
/// window it meant to stop is already running.
pub async fn cancel(app: &App, actor: Actor) -> Result<bool> {
    let _batch = app.batching.lock().await;
    cancel_unlocked(app, actor)
}

fn cancel_unlocked(app: &App, actor: Actor) -> Result<bool> {
    let Some(previous) = scheduled(app)? else {
        return Ok(false);
    };
    app.store.set_meta(SCHEDULED_KEY, "")?;
    for id in &previous.ids {
        if let Some(u) = app.store.update(*id)? {
            journal(
                app,
                NewDecision::new(action::PLAN, actor.clone())
                    .update(*id, &u.key)
                    .reason("batch cancelled"),
            );
        }
    }
    Ok(true)
}

/// Approves the batch and starts it in the background, in plan order,
/// stopping at the first failure. What can be refused — a stale plan,
/// another batch already running — is refused before this returns; the
/// batch itself never holds the HTTP request open, so a proxy timeout or a
/// page refresh cannot cancel it halfway and lose the outcome. Home polls
/// the plan for the running batch and then for the outcome, which is kept
/// for the rollback offer either way.
pub async fn start_batch(app: Arc<App>, ids: &[i64], actor: Actor) -> Result<()> {
    // One batch at a time: claim it before validating, so a scheduled window
    // firing at the same moment never races this approval, and the claim is
    // held by the background run until the outcome is persisted.
    let claim = app
        .batching
        .clone()
        .try_lock_owned()
        .map_err(|_| anyhow::anyhow!("batch already running"))?;
    let steps = approved_steps(&app, ids).await?;
    // Applying now takes over from any window approval this batch held: clear
    // it (journaled like a cancel) so the card does not keep promising it.
    cancel_unlocked(&app, actor.clone())?;
    mark_running(&app, &steps);
    tokio::spawn(async move {
        let _claim = claim;
        let outcome = run(&app, &steps, Vec::new(), actor).await;
        eprintln!(
            "planner: batch applied {:?}, failed {:?}, remaining {:?}",
            outcome.applied, outcome.failed, outcome.remaining
        );
    });
    Ok(())
}

fn mark_running(app: &App, steps: &[planner::Step]) {
    *app.planner_running
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = steps.iter().map(|s| s.id).collect();
}

async fn run(
    app: &App,
    steps: &[planner::Step],
    dropped: Vec<i64>,
    actor: Actor,
) -> LastOutcome {
    mark_running(app, steps);
    let outcome: Outcome = planner::run_batch(steps, |id| {
        let actor = actor.clone();
        async move { apply_in_batch(app, id, actor).await }
    })
    .await;
    let last = LastOutcome {
        at: now(),
        applied: outcome.applied,
        failed: outcome.failed,
        error: outcome.error,
        remaining: outcome.remaining,
        dropped,
        ..Default::default()
    };
    persist_outcome(&app.store, &last);
    app.planner_running
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    last
}

/// How long past its window a scheduled batch may still run. Dozy down
/// over a weekend must not fire Friday's approval on Monday morning: the
/// approval expires, journaled and notified as expired, and the owner
/// approves a fresh plan instead.
const SCHEDULED_EXPIRY: i64 = 24 * 3600;

fn past_expiry(at: i64, now: i64) -> bool {
    at < now - SCHEDULED_EXPIRY
}

fn expired_outcome(at: i64, ids: &[i64]) -> LastOutcome {
    LastOutcome {
        at,
        dropped: ids.to_vec(),
        expired: true,
        ..Default::default()
    }
}

async fn expire(app: &App, entry: &Scheduled) -> Result<()> {
    let actor = Actor::human(entry.actor_name.clone());
    for id in &entry.ids {
        if let Some(u) = app.store.update(*id)? {
            journal(
                app,
                NewDecision::new(action::PLAN, actor.clone())
                    .update(*id, &u.key)
                    .reason("batch window expired"),
            );
        }
    }
    let outcome = expired_outcome(now(), &entry.ids);
    persist_outcome(&app.store, &outcome);
    eprintln!("planner: scheduled batch expired: {:?}", entry.ids);
    if let Err(e) = notify::batch_expired(app, entry.ids.len()).await {
        eprintln!("planner: notification failed: {e:#}");
    }
    Ok(())
}

/// Runs the scheduled batch when its window arrives. Claimed by clearing
/// it first, so a crash mid-batch never replays it. Steps the fresh plan
/// no longer proposes are dropped and journaled, never forced.
pub async fn run_due(app: &App) -> Result<()> {
    let _batch = app.batching.lock().await;
    let Some(entry) = scheduled(app)? else {
        return Ok(());
    };
    if entry.at > now() {
        return Ok(());
    }
    app.store.set_meta(SCHEDULED_KEY, "")?;
    if past_expiry(entry.at, now()) {
        if let Err(e) = expire(app, &entry).await {
            // Nothing was run or journaled past the failing step: put the
            // approval back so the next tick retries instead of losing it.
            if let Ok(text) = serde_json::to_string(&entry) {
                let _ = app.store.set_meta(SCHEDULED_KEY, &text);
            }
            return Err(e);
        }
        return Ok(());
    }
    let actor = Actor::human(entry.actor_name.clone());
    let proposal = match propose(app).await {
        Ok(proposal) => proposal,
        Err(e) => {
            // Nothing ran yet: put the approval back so the next tick retries
            // instead of losing it silently.
            if let Ok(text) = serde_json::to_string(&entry) {
                let _ = app.store.set_meta(SCHEDULED_KEY, &text);
            }
            return Err(e);
        }
    };
    let steps: Vec<planner::Step> = proposal
        .plan
        .batch
        .into_iter()
        .filter(|s| entry.ids.contains(&s.id))
        .collect();
    let dropped: Vec<i64> = entry
        .ids
        .iter()
        .copied()
        .filter(|id| !steps.iter().any(|s| s.id == *id))
        .collect();
    for id in &dropped {
        if let Some(u) = app.store.update(*id)? {
            journal(
                app,
                NewDecision::new(action::PLAN, actor.clone())
                    .update(*id, &u.key)
                    .reason("batch step dropped"),
            );
        }
    }
    if steps.is_empty() {
        // Every step was dropped: the approval still gets an outcome and a
        // notification, so the card explains itself instead of vanishing.
        let outcome = LastOutcome {
            at: now(),
            dropped: dropped.clone(),
            ..Default::default()
        };
        persist_outcome(&app.store, &outcome);
        eprintln!("planner: batch dropped whole: {dropped:?}");
        if let Err(e) = notify::batch_dropped(app, dropped.len()).await {
            eprintln!("planner: notification failed: {e:#}");
        }
        return Ok(());
    }
    let outcome = run(app, &steps, dropped, actor).await;
    eprintln!(
        "planner: batch applied {:?}, failed {:?}, remaining {:?}, dropped {:?}",
        outcome.applied, outcome.failed, outcome.remaining, outcome.dropped
    );
    if outcome.failed.is_some()
        && let Err(e) = notify::batch_failed(
            app,
            outcome.applied.len(),
            outcome.remaining.len() + outcome.dropped.len(),
            outcome.error.as_deref().unwrap_or("failed"),
        )
        .await
    {
        eprintln!("planner: notification failed: {e:#}");
    }
    Ok(())
}

/// Resolves a local `HH:MM` window to its next occurrence (today if still
/// ahead, otherwise tomorrow).
pub fn next_window(at: &str) -> Result<i64> {
    let local = chrono::Local::now();
    next_window_from(at, local.naive_local(), |naive| {
        naive.and_local_timezone(chrono::Local).map(|dt| dt.timestamp())
    })
}

fn next_window_from(
    at: &str,
    local_now: chrono::NaiveDateTime,
    resolve: impl Fn(chrono::NaiveDateTime) -> chrono::LocalResult<i64>,
) -> Result<i64> {
    let time = chrono::NaiveTime::parse_from_str(at, "%H:%M").context("window must be HH:MM")?;
    let today = local_now.date().and_time(time);
    let naive = if today > local_now {
        today
    } else {
        today + chrono::Duration::days(1)
    };
    // A window inside the spring-forward gap does not exist that day:
    // resolve to the same time the next day instead of refusing the
    // approval outright once a year.
    resolve(naive)
        .earliest()
        .or_else(|| resolve(naive + chrono::Duration::days(1)).earliest())
        .context("window does not exist in this timezone")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let path =
            std::env::temp_dir().join(format!("dozy-planner-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Store::open(&path).unwrap(), path)
    }

    #[test]
    fn a_dropped_outcome_persists_and_dismisses() {
        let (store, path) = store("dropped-outcome");
        // An outcome stored before dropped steps were recorded still reads.
        store
            .set_meta(
                OUTCOME_KEY,
                r#"{"at":1,"applied":[2],"failed":null,"error":null,"remaining":[]}"#,
            )
            .unwrap();
        let old = read_outcome(&store).unwrap().unwrap();
        assert_eq!(old.applied, [2]);
        assert!(old.dropped.is_empty());
        assert!(!old.expired);
        // A whole batch dropped at its window: persisted, then dismissed once.
        persist_outcome(
            &store,
            &LastOutcome {
                at: 3,
                dropped: vec![4, 5],
                ..Default::default()
            },
        );
        let outcome = read_outcome(&store).unwrap().unwrap();
        assert_eq!(outcome.dropped, [4, 5]);
        assert!(outcome.applied.is_empty() && outcome.failed.is_none());
        assert!(dismiss_stored_outcome(&store).unwrap());
        assert!(read_outcome(&store).unwrap().is_none());
        assert!(!dismiss_stored_outcome(&store).unwrap());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_expired_outcome_is_marked_expired() {
        let (store, path) = store("expired-outcome");
        let outcome = expired_outcome(9, &[4, 5]);
        assert!(outcome.expired);
        persist_outcome(&store, &outcome);
        let read = read_outcome(&store).unwrap().unwrap();
        assert!(read.expired);
        assert_eq!(read.dropped, [4, 5]);
        assert!(read.applied.is_empty() && read.failed.is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_scheduled_batch_expires_only_after_a_full_day() {
        assert!(!past_expiry(1_000, 1_000 + SCHEDULED_EXPIRY));
        assert!(past_expiry(1_000, 1_001 + SCHEDULED_EXPIRY));
    }

    #[test]
    fn a_window_in_the_spring_forward_gap_moves_to_the_next_day() {
        let now = chrono::NaiveDate::from_ymd_opt(2027, 3, 14)
            .unwrap()
            .and_hms_opt(1, 0, 0)
            .unwrap();
        let day = now.date();
        let next_day = chrono::NaiveDate::from_ymd_opt(2027, 3, 15)
            .unwrap()
            .and_hms_opt(2, 30, 0)
            .unwrap();
        let at = next_window_from("02:30", now, |naive| {
            if naive.date() == day {
                chrono::LocalResult::None
            } else {
                chrono::LocalResult::Single(naive.and_utc().timestamp())
            }
        })
        .unwrap();
        assert_eq!(at, next_day.and_utc().timestamp());
    }
}
