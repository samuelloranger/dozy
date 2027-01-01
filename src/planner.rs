//! The smart update planner (#18): a deterministic proposal, never an
//! authorization. It groups the waiting updates that are safe to run as one
//! operation, orders them so a service follows the services it depends on,
//! names why everything else was left out, and suggests a maintenance
//! window from when the owner actually applies updates. Approving the plan
//! goes through the same apply path (and the same hard stops) as approving
//! each update on its own. No AI is consulted: with a summarizer connected
//! it may explain an update, it never reorders or admits one here.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One waiting update, reduced to what the planner may decide on.
#[derive(Debug, Clone, Default)]
pub struct Candidate {
    pub id: i64,
    pub key: String,
    pub status: String,
    /// Waiting for the clock, not for the owner (auto lane, maturing).
    pub scheduled: bool,
    pub major: bool,
    pub risk_score: Option<i64>,
    /// `low` / `medium` / `high` / `unknown`.
    pub risk_level: String,
    /// Guards applying now would cross, as `policy::overridden_guards` names them.
    pub guards: Vec<String>,
    pub stateful: bool,
    pub backup_fresh: bool,
    pub pinned: bool,
    /// Lane `never`, ignored, or opted out by label.
    pub excluded_lane: bool,
    /// The container is gone or changed since the update was recorded.
    pub not_running: bool,
    /// Compose could not be read, so dependency order is unknown.
    pub dependencies_unknown: bool,
    /// Service keys (`project/service`) this one depends on, from Compose.
    pub depends_on: Vec<String>,
    /// Service keys recreated with this one (itself, network dependents).
    pub restarts: Vec<String>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: i64,
    pub key: String,
    /// Dependencies that are in the batch and therefore run first.
    pub after: Vec<String>,
    pub restarts: Vec<String>,
    /// A fresh backup is taken/required before this step. Stateful services
    /// are excluded from the batch, so this is a statement, not a promise
    /// the planner can waive: it stays false until they are admitted.
    pub backup: bool,
    /// The version a rollback returns to.
    pub rollback_to: Option<String>,
    pub to_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Excluded {
    pub id: i64,
    pub key: String,
    /// Stable reason codes; the page translates them.
    pub reasons: Vec<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub batch: Vec<Step>,
    pub excluded: Vec<Excluded>,
}

/// Why a candidate stays out of the safe batch, in the order the page shows
/// them. Empty means it may join.
fn exclusion_reasons(c: &Candidate, risk_threshold: i64) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if c.excluded_lane {
        reasons.push("excluded lane");
    }
    if c.pinned {
        reasons.push("pinned");
    }
    if c.status == "snoozed" {
        reasons.push("snoozed");
    } else if c.status == "held" {
        // A deliberate hold is the owner's decision: a batch approval must
        // not lift it as a side effect. Releasing it stays its own action.
        reasons.push("held");
    } else if c.status != "pending" {
        reasons.push("not waiting");
    }
    if c.scheduled {
        reasons.push("scheduled");
    }
    if c.not_running {
        reasons.push("not running");
    }
    if c.dependencies_unknown {
        reasons.push("dependencies unknown");
    }
    if c.major {
        reasons.push("major version");
    }
    if c.risk_level == "high" || c.risk_score.is_some_and(|score| score >= risk_threshold) {
        reasons.push("high risk");
    } else if c.risk_level == "unknown" {
        reasons.push("unknown risk");
    }
    if c.stateful {
        reasons.push(if c.backup_fresh {
            "stateful service"
        } else {
            "no fresh backup"
        });
    }
    // Any other guard an individual apply would cross keeps it out too: the
    // batch is the safe set, not a way around a guard. The ones already
    // named above are not repeated.
    for guard in &c.guards {
        let code = match guard.as_str() {
            "breaking changes" => "breaking changes",
            "maturing" => "maturing",
            "no summary" => "no summary",
            _ => continue,
        };
        if !reasons.contains(&code) {
            reasons.push(code);
        }
    }
    reasons
}

/// Builds the proposed batch: safe candidates in dependency order (a
/// dependency that is itself waiting and admitted runs first), at most
/// `max_batch` of them, everything else excluded with its reasons. A
/// candidate whose waiting dependency was excluded is excluded too, so the
/// batch never updates an app ahead of the database update it waits on.
/// One candidate per service key. `waiting()` can return several rows for
/// the same service (an old snoozed or held row beside the newer pending
/// one); the plan must speak about one of them, the live one: pending
/// first, then held, then snoozed, the newest row within a status. The
/// superseded rows are not proposed and not listed as excluded either —
/// they are not a second decision about the service.
fn dedupe(candidates: &[Candidate]) -> Vec<&Candidate> {
    fn rank(status: &str) -> u8 {
        match status {
            "pending" => 0,
            "held" => 1,
            "snoozed" => 2,
            _ => 3,
        }
    }
    let mut kept: Vec<&Candidate> = Vec::new();
    let mut position: HashMap<&str, usize> = HashMap::new();
    for c in candidates {
        match position.get(c.key.as_str()) {
            None => {
                position.insert(c.key.as_str(), kept.len());
                kept.push(c);
            }
            Some(&index) => {
                let current = kept[index];
                if (rank(&c.status), std::cmp::Reverse(c.id))
                    < (rank(&current.status), std::cmp::Reverse(current.id))
                {
                    kept[index] = c;
                }
            }
        }
    }
    kept
}

pub fn build(candidates: &[Candidate], max_batch: usize, risk_threshold: i64) -> Plan {
    let candidates = dedupe(candidates);
    let by_key: HashMap<&str, &Candidate> =
        candidates.iter().map(|c| (c.key.as_str(), *c)).collect();
    let mut reasons: BTreeMap<i64, Vec<&'static str>> = candidates
        .iter()
        .map(|c| (c.id, exclusion_reasons(c, risk_threshold)))
        .collect();

    // Exclusion propagates to dependents, to a fixed point.
    loop {
        let mut changed = false;
        for c in &candidates {
            if !reasons[&c.id].is_empty() {
                continue;
            }
            let blocked = c.depends_on.iter().any(|dep| {
                by_key
                    .get(dep.as_str())
                    .is_some_and(|d| !reasons[&d.id].is_empty())
            });
            if blocked {
                reasons.get_mut(&c.id).unwrap().push("dependency excluded");
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let admitted: Vec<&Candidate> = candidates
        .iter()
        .copied()
        .filter(|c| reasons[&c.id].is_empty())
        .collect();
    // Ordering speaks only about admitted candidates: a key lookup must
    // never hand back an excluded row for an admitted service.
    let admitted_by_key: HashMap<&str, &Candidate> =
        admitted.iter().map(|c| (c.key.as_str(), *c)).collect();
    let admitted_keys: BTreeSet<&str> = admitted.iter().map(|c| c.key.as_str()).collect();

    // Kahn's algorithm, ties broken by key so the plan is stable.
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in &admitted {
        let deps: Vec<&str> = c
            .depends_on
            .iter()
            .map(String::as_str)
            .filter(|dep| admitted_keys.contains(dep) && *dep != c.key)
            .collect();
        indegree.insert(c.key.as_str(), deps.len());
        for dep in deps {
            dependents.entry(dep).or_default().push(c.key.as_str());
        }
    }
    let mut ready: BTreeSet<&str> = indegree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(key, _)| *key)
        .collect();
    let mut ordered: Vec<&Candidate> = Vec::new();
    while let Some(key) = ready.iter().next().copied() {
        ready.remove(key);
        ordered.push(admitted_by_key[key]);
        for dependent in dependents.get(key).into_iter().flatten() {
            let degree = indegree.get_mut(dependent).unwrap();
            *degree -= 1;
            if *degree == 0 {
                ready.insert(dependent);
            }
        }
    }
    // Whatever never became ready sits on a dependency cycle, or depends on
    // one: cycle members are named, and their dependents are named as waiting
    // on an excluded dependency. `ordered` is already clean either way.
    if ordered.len() < admitted.len() {
        let placed: BTreeSet<&str> = ordered.iter().map(|c| c.key.as_str()).collect();
        let unplaced: BTreeSet<&str> = admitted
            .iter()
            .map(|c| c.key.as_str())
            .filter(|key| !placed.contains(key))
            .collect();
        for c in &admitted {
            let key = c.key.as_str();
            if placed.contains(key) {
                continue;
            }
            // A path from any of its dependencies back to `key` within the
            // unplaced nodes means `key` itself is on the cycle.
            let mut stack: Vec<&str> = c
                .depends_on
                .iter()
                .map(String::as_str)
                .filter(|dep| unplaced.contains(dep))
                .collect();
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            let mut in_cycle = false;
            while let Some(node) = stack.pop() {
                if node == key {
                    in_cycle = true;
                    break;
                }
                if !seen.insert(node) {
                    continue;
                }
                if let Some(dep) = admitted_by_key.get(node) {
                    stack.extend(
                        dep.depends_on
                            .iter()
                            .map(String::as_str)
                            .filter(|d| unplaced.contains(d)),
                    );
                }
            }
            reasons.get_mut(&c.id).unwrap().push(if in_cycle {
                "dependency cycle"
            } else {
                "dependency excluded"
            });
        }
    }

    let mut batch = Vec::new();
    for c in ordered {
        if batch.len() >= max_batch.max(1) {
            reasons.get_mut(&c.id).unwrap().push("batch full");
            continue;
        }
        // A dependency listed twice, or on itself, is Compose noise: the
        // step names each predecessor once and never itself.
        let mut after: Vec<String> = Vec::new();
        for dep in &c.depends_on {
            if dep != &c.key && admitted_keys.contains(dep.as_str()) && !after.contains(dep) {
                after.push(dep.clone());
            }
        }
        batch.push(Step {
            id: c.id,
            key: c.key.clone(),
            after,
            restarts: if c.restarts.is_empty() {
                vec![c.key.clone()]
            } else {
                c.restarts.clone()
            },
            backup: false,
            rollback_to: c.from_version.clone(),
            to_version: c.to_version.clone(),
        });
    }
    // A step whose dependency fell out through the batch cap would run out
    // of order: drop such steps (and, transitively, their dependents).
    loop {
        let in_batch: BTreeSet<&str> = batch.iter().map(|s| s.key.as_str()).collect();
        let Some(position) = batch
            .iter()
            .position(|s| s.after.iter().any(|dep| !in_batch.contains(dep.as_str())))
        else {
            break;
        };
        let dropped = batch.remove(position);
        reasons.get_mut(&dropped.id).unwrap().push("batch full");
    }

    let excluded = candidates
        .iter()
        .copied()
        .filter(|c| !reasons[&c.id].is_empty())
        .map(|c| Excluded {
            id: c.id,
            key: c.key.clone(),
            reasons: reasons[&c.id].clone(),
        })
        .collect();
    Plan { batch, excluded }
}

/// A suggested maintenance window and the evidence behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// Local `HH:MM`.
    pub at: String,
    /// `configured`, `history` or `default`.
    pub source: &'static str,
    /// Past applies in the suggested hour.
    pub applies: usize,
    /// Past snoozes in the suggested hour (the owner pushed work away then).
    pub snoozes: usize,
}

/// Suggests a window from local times the owner applied updates and snoozed
/// them. Applies attract, snoozes repel; the minute is the median apply
/// minute in the winning hour, rounded to a quarter hour. A configured
/// window always wins and is reported as such.
pub fn suggest_window(
    configured: Option<&str>,
    applies: &[(u32, u32)],
    snoozes: &[(u32, u32)],
    fallback: Option<&str>,
) -> Window {
    if let Some(at) = configured.filter(|at| !at.is_empty()) {
        return Window {
            at: at.to_string(),
            source: "configured",
            applies: applies
                .iter()
                .filter(|(hour, _)| at.starts_with(&format!("{hour:02}:")))
                .count(),
            snoozes: snoozes
                .iter()
                .filter(|(hour, _)| at.starts_with(&format!("{hour:02}:")))
                .count(),
        };
    }
    if applies.is_empty() {
        return Window {
            at: fallback
                .filter(|at| !at.is_empty())
                .unwrap_or("03:00")
                .to_string(),
            source: "default",
            applies: 0,
            snoozes: 0,
        };
    }
    let mut best: Option<(i64, u32)> = None;
    for hour in 0..24u32 {
        let applied = applies.iter().filter(|(h, _)| *h == hour).count() as i64;
        if applied == 0 {
            continue;
        }
        let snoozed = snoozes.iter().filter(|(h, _)| *h == hour).count() as i64;
        let score = applied * 2 - snoozed * 3;
        // Ties go to the hour with more applies, then the earlier hour.
        let better = match best {
            None => true,
            Some((best_score, best_hour)) => {
                score > best_score
                    || (score == best_score
                        && applied > applies.iter().filter(|(h, _)| *h == best_hour).count() as i64)
            }
        };
        if better {
            best = Some((score, hour));
        }
    }
    let (_, hour) = best.expect("at least one apply");
    // The evidence counts belong to the hour the applies happened in, even
    // when rounding the median minute moves the suggestion to the next hour.
    let applied_in_hour = applies.iter().filter(|(h, _)| *h == hour).count();
    let snoozed_in_hour = snoozes.iter().filter(|(h, _)| *h == hour).count();
    let mut minutes: Vec<u32> = applies
        .iter()
        .filter(|(h, _)| *h == hour)
        .map(|(_, m)| *m)
        .collect();
    minutes.sort_unstable();
    let median = minutes[minutes.len() / 2];
    let rounded = (median + 7) / 15 * 15;
    // Rounding :53 up lands on the next hour, not :00 of the same one.
    let (hour, minute) = if rounded >= 60 {
        ((hour + 1) % 24, rounded - 60)
    } else {
        (hour, rounded)
    };
    Window {
        at: format!("{hour:02}:{minute:02}"),
        source: "history",
        applies: applied_in_hour,
        snoozes: snoozed_in_hour,
    }
}

/// Compose dependencies per project, cached while the waiting set is
/// unchanged: Home refetches the plan on every refresh tick, and each
/// uncached proposal shells out to `docker compose config` per project.
/// Only successful reads are cached, so a project whose compose files
/// could not be read is retried on the next proposal instead of staying
/// unreadable until the waiting set moves.
#[derive(Debug, Default)]
pub struct DependencyCache {
    signature: Vec<(i64, String)>,
    dependencies: HashMap<String, HashMap<String, Vec<String>>>,
}

impl DependencyCache {
    /// The cached map for exactly this waiting set, if it was stored for it.
    pub fn get(
        &self,
        waiting: &[(i64, String)],
    ) -> Option<HashMap<String, HashMap<String, Vec<String>>>> {
        (self.signature == waiting).then(|| self.dependencies.clone())
    }

    /// Stores reads for a waiting set. A different set replaces the cache
    /// whole; the same set merges, so a retried project joins the others.
    pub fn store(
        &mut self,
        waiting: &[(i64, String)],
        dependencies: HashMap<String, HashMap<String, Vec<String>>>,
    ) {
        if self.signature != waiting {
            self.signature = waiting.to_vec();
            self.dependencies = dependencies;
        } else {
            self.dependencies.extend(dependencies);
        }
    }
}

/// The outcome of running a batch: what landed, where it stopped, what
/// never ran. A failure stops the batch; it never plows ahead.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub applied: Vec<i64>,
    pub failed: Option<i64>,
    pub error: Option<String>,
    pub remaining: Vec<i64>,
}

/// Runs `steps` in order through `apply`, stopping at the first failure.
pub async fn run_batch<F, Fut>(steps: &[Step], mut apply: F) -> Outcome
where
    F: FnMut(i64) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    let mut outcome = Outcome::default();
    for (index, step) in steps.iter().enumerate() {
        match apply(step.id).await {
            Ok(()) => outcome.applied.push(step.id),
            Err(e) => {
                outcome.failed = Some(step.id);
                outcome.error = Some(format!("{e:#}"));
                outcome.remaining = steps[index + 1..].iter().map(|s| s.id).collect();
                return outcome;
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(id: i64, key: &str) -> Candidate {
        Candidate {
            id,
            key: key.into(),
            status: "pending".into(),
            risk_level: "low".into(),
            risk_score: Some(5),
            from_version: Some("1.0.0".into()),
            to_version: Some("1.0.1".into()),
            ..Default::default()
        }
    }

    #[test]
    fn dependencies_run_before_the_services_that_use_them() {
        let mut app = candidate(2, "shop/app");
        app.depends_on = vec!["shop/db".into(), "shop/cache".into()];
        let plan = build(
            &[app, candidate(1, "shop/db"), candidate(3, "shop/cache")],
            10,
            60,
        );
        let keys: Vec<&str> = plan.batch.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["shop/cache", "shop/db", "shop/app"]);
        assert_eq!(plan.batch[2].after, ["shop/db", "shop/cache"]);
        assert!(plan.excluded.is_empty());
    }

    #[test]
    fn a_duplicated_or_self_dependency_is_named_once() {
        let mut app = candidate(2, "shop/app");
        app.depends_on = vec!["shop/db".into(), "shop/db".into(), "shop/app".into()];
        let plan = build(&[app, candidate(1, "shop/db")], 10, 60);
        assert_eq!(plan.batch.len(), 2);
        assert_eq!(plan.batch[1].after, ["shop/db"]);
    }

    #[test]
    fn risky_items_are_separated_with_their_reasons() {
        let mut major = candidate(1, "a/major");
        major.major = true;
        let mut risky = candidate(2, "a/risky");
        risky.risk_level = "high".into();
        risky.risk_score = Some(80);
        let mut stateful = candidate(3, "a/db");
        stateful.stateful = true;
        let mut pinned = candidate(4, "a/pinned");
        pinned.pinned = true;
        let mut never = candidate(5, "a/never");
        never.excluded_lane = true;
        let mut unknown = candidate(6, "a/unknown");
        unknown.risk_level = "unknown".into();
        unknown.risk_score = None;
        let plan = build(
            &[
                major,
                risky,
                stateful,
                pinned,
                never,
                unknown,
                candidate(7, "a/safe"),
            ],
            10,
            60,
        );
        assert_eq!(plan.batch.len(), 1);
        let reasons = |id: i64| {
            plan.excluded
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .reasons
                .clone()
        };
        assert_eq!(reasons(1), ["major version"]);
        assert_eq!(reasons(2), ["high risk"]);
        assert_eq!(reasons(3), ["no fresh backup"]);
        assert_eq!(reasons(4), ["pinned"]);
        assert_eq!(reasons(5), ["excluded lane"]);
        assert_eq!(reasons(6), ["unknown risk"]);
    }

    #[test]
    fn a_stateful_service_with_a_fresh_backup_still_waits_outside_the_batch() {
        let mut db = candidate(1, "a/db");
        db.stateful = true;
        db.backup_fresh = true;
        let plan = build(&[db], 10, 60);
        assert!(plan.batch.is_empty());
        assert_eq!(plan.excluded[0].reasons, ["stateful service"]);
    }

    #[test]
    fn an_excluded_dependency_excludes_its_dependents() {
        let mut db = candidate(1, "shop/db");
        db.major = true;
        let mut app = candidate(2, "shop/app");
        app.depends_on = vec!["shop/db".into()];
        let mut front = candidate(3, "shop/front");
        front.depends_on = vec!["shop/app".into()];
        let plan = build(&[db, app, front], 10, 60);
        assert!(plan.batch.is_empty());
        assert_eq!(plan.excluded.len(), 3);
        assert!(plan.excluded.iter().all(|e| !e.reasons.is_empty()));
    }

    #[test]
    fn cycles_and_the_batch_cap_are_named_not_hidden() {
        let mut a = candidate(1, "p/a");
        a.depends_on = vec!["p/b".into()];
        let mut b = candidate(2, "p/b");
        b.depends_on = vec!["p/a".into()];
        let plan = build(
            &[
                a,
                b,
                candidate(3, "p/c"),
                candidate(4, "p/d"),
                candidate(5, "p/e"),
            ],
            2,
            60,
        );
        assert_eq!(plan.batch.len(), 2);
        let reasons = |id: i64| {
            plan.excluded
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.reasons.clone())
        };
        assert_eq!(reasons(1).unwrap(), ["dependency cycle"]);
        assert_eq!(reasons(2).unwrap(), ["dependency cycle"]);
        assert_eq!(reasons(5).unwrap(), ["batch full"]);
    }

    #[test]
    fn a_dependent_of_a_cycle_waits_on_an_excluded_dependency() {
        let mut a = candidate(1, "p/a");
        a.depends_on = vec!["p/b".into()];
        let mut b = candidate(2, "p/b");
        b.depends_on = vec!["p/a".into()];
        let mut c = candidate(3, "p/c");
        c.depends_on = vec!["p/a".into()];
        let plan = build(&[a, b, c], 10, 60);
        assert!(plan.batch.is_empty());
        let reasons = |id: i64| {
            plan.excluded
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.reasons.clone())
                .unwrap()
        };
        assert_eq!(reasons(1), ["dependency cycle"]);
        assert_eq!(reasons(2), ["dependency cycle"]);
        assert_eq!(reasons(3), ["dependency excluded"]);
    }

    #[test]
    fn snoozed_and_scheduled_updates_are_not_proposed() {
        let mut snoozed = candidate(1, "a/snoozed");
        snoozed.status = "snoozed".into();
        let mut scheduled = candidate(2, "a/scheduled");
        scheduled.scheduled = true;
        let plan = build(&[snoozed, scheduled], 10, 60);
        assert!(plan.batch.is_empty());
        assert_eq!(plan.excluded[0].reasons, ["snoozed"]);
        assert_eq!(plan.excluded[1].reasons, ["scheduled"]);
    }

    #[test]
    fn the_window_follows_apply_times_and_avoids_snooze_hours() {
        let applies = [(21, 10), (21, 40), (21, 20), (9, 0), (9, 30)];
        let snoozes = [(9, 5), (9, 50)];
        let window = suggest_window(None, &applies, &snoozes, None);
        assert_eq!(window.at, "21:15");
        assert_eq!(window.source, "history");
        assert_eq!(window.applies, 3);
        // A configured window wins; no history falls back honestly.
        assert_eq!(
            suggest_window(Some("04:30"), &applies, &snoozes, None).source,
            "configured"
        );
        let empty = suggest_window(None, &[], &[], Some("06:00"));
        assert_eq!((empty.at.as_str(), empty.source), ("06:00", "default"));
        assert_eq!(suggest_window(None, &[], &[], None).at, "03:00");
        // Rounding past :52 advances the hour instead of wrapping to :00,
        // and the evidence counts stay with the hour the applies happened in.
        let late = suggest_window(None, &[(21, 53), (21, 55)], &[(21, 5)], None);
        assert_eq!(late.at, "22:00");
        assert_eq!(late.applies, 2);
        assert_eq!(late.snoozes, 1);
    }

    #[test]
    fn duplicate_rows_for_one_service_propose_the_live_one() {
        // An old snoozed row beside the newer pending one, in both orders:
        // the pending row is proposed, the snoozed one is not listed at all.
        let mut snoozed = candidate(1, "shop/db");
        snoozed.status = "snoozed".into();
        let pending = candidate(2, "shop/db");
        for rows in [
            vec![snoozed.clone(), pending.clone()],
            vec![pending.clone(), snoozed.clone()],
        ] {
            let plan = build(&rows, 10, 60);
            assert_eq!(plan.batch.len(), 1);
            assert_eq!(plan.batch[0].id, 2);
            assert!(plan.excluded.is_empty());
        }
        // Within one status the newest row wins.
        let plan = build(&[candidate(3, "a/x"), candidate(4, "a/x")], 10, 60);
        assert_eq!(plan.batch[0].id, 4);
        // A dependent of a duplicated service follows the admitted row, and
        // ordering never hands back the excluded row's id.
        let mut app = candidate(5, "shop/app");
        app.depends_on = vec!["shop/db".into()];
        let plan = build(&[app, pending, snoozed], 10, 60);
        let ids: Vec<i64> = plan.batch.iter().map(|s| s.id).collect();
        assert_eq!(ids, [2, 5]);
        assert!(plan.excluded.is_empty());
        // A held row beside a pending one does not block the pending update.
        let mut held = candidate(6, "a/y");
        held.status = "held".into();
        let plan = build(&[held, candidate(7, "a/y")], 10, 60);
        assert_eq!(plan.batch[0].id, 7);
    }

    #[test]
    fn a_held_update_is_never_admitted_to_the_batch() {
        let mut held = candidate(1, "a/held");
        held.status = "held".into();
        let mut app = candidate(2, "a/app");
        app.depends_on = vec!["a/held".into()];
        let plan = build(&[held, app], 10, 60);
        assert!(plan.batch.is_empty());
        let reasons = |id: i64| {
            plan.excluded
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .reasons
                .clone()
        };
        assert_eq!(reasons(1), ["held"]);
        assert_eq!(reasons(2), ["dependency excluded"]);
    }

    #[test]
    fn the_dependency_cache_follows_the_waiting_set() {
        let waiting = vec![(1, "shop/db".to_string()), (2, "shop/app".to_string())];
        let deps = HashMap::from([(
            "shop".to_string(),
            HashMap::from([("app".to_string(), vec!["db".to_string()])]),
        )]);
        let mut cache = DependencyCache::default();
        assert!(cache.get(&waiting).is_none());
        cache.store(&waiting, deps.clone());
        assert_eq!(cache.get(&waiting), Some(deps));
        // A changed waiting set invalidates; storing for it replaces whole.
        let changed = vec![(1, "shop/db".to_string())];
        assert!(cache.get(&changed).is_none());
        cache.store(&changed, HashMap::new());
        assert_eq!(cache.get(&changed), Some(HashMap::new()));
        assert!(cache.get(&waiting).is_none());
        // Same set merges: a retried project joins without dropping others.
        cache.store(
            &changed,
            HashMap::from([("shop".to_string(), HashMap::new())]),
        );
        assert_eq!(cache.get(&changed).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_failed_step_stops_the_batch() {
        let steps: Vec<Step> = (1..=4)
            .map(|id| Step {
                id,
                key: format!("p/s{id}"),
                after: Vec::new(),
                restarts: Vec::new(),
                backup: false,
                rollback_to: None,
                to_version: None,
            })
            .collect();
        let outcome = run_batch(&steps, |id| async move {
            if id == 2 {
                anyhow::bail!("did not come up")
            } else {
                Ok(())
            }
        })
        .await;
        assert_eq!(outcome.applied, [1]);
        assert_eq!(outcome.failed, Some(2));
        assert_eq!(outcome.remaining, [3, 4]);
        assert!(outcome.error.unwrap().contains("did not come up"));
    }
}
