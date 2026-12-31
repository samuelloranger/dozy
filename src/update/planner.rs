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
}

const SCHEDULED_KEY: &str = "planner_scheduled";
const OUTCOME_KEY: &str = "planner_last_outcome";

pub struct Proposal {
    pub plan: Plan,
    pub window: Window,
    pub scheduled: Option<Scheduled>,
    pub last_outcome: Option<LastOutcome>,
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
    // ordering them blind would break the one promise the plan makes.
    let mut dependencies: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
    let mut unreadable: HashSet<String> = HashSet::new();
    let mut projects: BTreeMap<String, Project> = BTreeMap::new();
    for c in running.values() {
        projects
            .entry(c.project.clone())
            .or_insert_with(|| Project::from(c));
    }
    for (name, project) in &projects {
        if !waiting
            .iter()
            .any(|u| u.key.starts_with(&format!("{name}/")))
        {
            continue;
        }
        match project.dependencies().await {
            Ok(deps) => {
                dependencies.insert(name.clone(), deps);
            }
            Err(e) => {
                eprintln!("planner: dependencies of {name}: {e:#}");
                unreadable.insert(name.clone());
            }
        }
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
    Ok(app
        .store
        .meta(OUTCOME_KEY)?
        .and_then(|text| serde_json::from_str(&text).ok()))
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
pub async fn schedule(app: &App, ids: &[i64], at: i64, actor: Actor) -> Result<Scheduled> {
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

/// Cancels the scheduled batch, journaled per update it held.
pub fn cancel(app: &App, actor: Actor) -> Result<bool> {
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

/// Approves and runs the batch now, in plan order, stopping at the first
/// failure. Each apply journals its own decision; the outcome is kept for
/// the rollback offer.
pub async fn apply_batch(app: &App, ids: &[i64], actor: Actor) -> Result<LastOutcome> {
    // One batch at a time: a scheduled window firing at the same moment never
    // races this approval into a spurious "not waiting" failure.
    let _batch = app.batching.lock().await;
    let steps = approved_steps(app, ids).await?;
    // Applying now takes over from any window approval this batch held: clear
    // it (journaled like a cancel) so the card does not keep promising it.
    cancel(app, actor.clone())?;
    Ok(run(app, &steps, actor).await)
}

async fn run(app: &App, steps: &[planner::Step], actor: Actor) -> LastOutcome {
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
    };
    if let Ok(text) = serde_json::to_string(&last) {
        let _ = app.store.set_meta(OUTCOME_KEY, &text);
    }
    last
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
    for id in &entry.ids {
        if !steps.iter().any(|s| s.id == *id)
            && let Some(u) = app.store.update(*id)?
        {
            journal(
                app,
                NewDecision::new(action::PLAN, actor.clone())
                    .update(*id, &u.key)
                    .reason("batch step dropped"),
            );
        }
    }
    if steps.is_empty() {
        return Ok(());
    }
    let outcome = run(app, &steps, actor).await;
    eprintln!(
        "planner: batch applied {:?}, failed {:?}, remaining {:?}",
        outcome.applied, outcome.failed, outcome.remaining
    );
    if outcome.failed.is_some()
        && let Err(e) = notify::batch_failed(
            app,
            outcome.applied.len(),
            outcome.remaining.len(),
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
    let time = chrono::NaiveTime::parse_from_str(at, "%H:%M").context("window must be HH:MM")?;
    let local = chrono::Local::now();
    let today = local.date_naive().and_time(time);
    let naive = if today > local.naive_local() {
        today
    } else {
        today + chrono::Duration::days(1)
    };
    Ok(naive
        .and_local_timezone(chrono::Local)
        .earliest()
        .context("window does not exist in this timezone")?
        .timestamp())
}
