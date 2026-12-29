//! What Dozy is allowed to do with a service: its lane, its age limit, its backups.

use crate::docker::Container;
use crate::policy::{Candidate, Lane};
use crate::store::Update;
use crate::{App, now};
use std::path::Path;
use std::time::Duration;

pub fn lane(app: &App, c: &Container) -> Lane {
    if c.opted_out {
        return Lane::Never;
    }
    app.config().services.get(&c.key()).and_then(|s| s.lane).unwrap_or(app.config().default_lane)
}

pub fn stateful(app: &App, key: &str) -> bool {
    app.config().services.get(key).is_some_and(|s| s.backup.is_some())
}

/// How long a new image waits before Dozy applies it by itself.
fn min_age(app: &App, key: &str) -> i64 {
    let config = app.config();
    let text = config.services.get(key).and_then(|s| s.min_age.as_ref()).unwrap_or(&config.min_age);
    crate::config::duration(text).map_or(0, |d| d.as_secs() as i64)
}

/// A non-empty dump for this service, younger than `backup_max_age`.
pub fn backup_fresh(app: &App, key: &str) -> bool {
    let config = app.config();
    let Some(prefix) = config.services.get(key).and_then(|s| s.backup.as_deref()) else { return false };
    let Some(base) = &config.backup_dir else { return false };
    let Ok(max_age) = crate::config::duration(&config.backup_max_age) else { return false };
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

/// Guards applying this update now would cross, recomputed server-side from
/// the update and the configuration. The page only displays them.
pub fn guards(app: &App, u: &Update) -> Vec<&'static str> {
    crate::policy::overridden_guards(&candidate_with(app, u, Lane::Auto))
}

/// Seconds of min-age still to wait, when that guard is crossed.
pub fn maturing_seconds(app: &App, u: &Update) -> i64 {
    (min_age(app, &u.key) - (now() - u.detected_at)).max(0)
}

pub(crate) fn candidate<'a>(app: &App, c: &Container, u: &'a Update) -> Candidate<'a> {
    candidate_with(app, u, lane(app, c))
}

/// The level as a static string, so the candidate can hold it by reference.
fn level_str(level: &str) -> Option<&'static str> {
    match level {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "unknown" => Some("unknown"),
        _ => None,
    }
}

fn candidate_with<'a>(app: &App, u: &'a Update, floor: Lane) -> Candidate<'a> {
    let assessment = u.risk_assessment();
    Candidate {
        floor,
        from_version: u.from_version.as_deref(),
        to_version: u.to_version.as_deref(),
        risk: u.risk.as_deref(),
        summary_failed: u.brain_error.is_some(),
        stateful: stateful(app, &u.key),
        backup_fresh: backup_fresh(app, &u.key),
        mature: now() - u.detected_at >= min_age(app, &u.key),
        risk_score: assessment.score,
        risk_level: level_str(&assessment.level),
        risk_threshold: app.config().risk_threshold,
        unknown_risk: app.config().unknown_risk,
    }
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
}
