//! The rows, and how an update is read back from one.

use crate::risk::{self, Assessment, Finding, Level};
use rusqlite::Row;

#[derive(Debug, Clone, Default)]
pub struct Update {
    pub id: i64,
    pub key: String,
    pub image_ref: String,
    /// The new tag reference when the owner bumped a written tag in the compose file.
    pub to_ref: Option<String>,
    pub from_image: String,
    pub to_image: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub from_revision: Option<String>,
    pub to_revision: Option<String>,
    pub source: Option<String>,
    pub applied_at: i64,
    pub detected_at: i64,
    pub status: String,
    pub reason: Option<String>,
    pub stop_requested: bool,
    pub probe_failures: i64,
    pub probe_successes: i64,
    pub next_checkpoint: i64,
    pub decided_at: Option<i64>,
    pub log_excerpt: Option<String>,
    pub notes_url: Option<String>,
    pub notes_kind: Option<String>,
    pub summary: Option<String>,
    pub risk: Option<String>,
    pub breaking: Vec<String>,
    /// Deterministic notes analysis (#17); `None` on rows from before it.
    pub risk_score: Option<i64>,
    pub risk_level: Option<String>,
    pub risk_reasons: Vec<String>,
    pub risk_findings: Vec<Finding>,
    pub brain_error: Option<String>,
    pub attempts: i64,
    /// `observed` (someone else applied it), `dozy` or `deploy`.
    pub origin: String,
    pub target_digest: Option<String>,
    /// Why the last attempt to act on it did not go through.
    pub last_error: Option<String>,
    /// When a snoozed update is proposed again (status `snoozed` only).
    pub defer_until: Option<i64>,
    /// Post-update verification (#19): `healthy`/`degraded`/`failed`, `None`
    /// until the window ends or a hard failure lands inside it. Stored with
    /// its evidence so the learning loop (#16) can read it per service.
    pub verify_verdict: Option<String>,
    pub verify_reason: Option<String>,
    pub verify_evidence: Vec<String>,
    pub verify_at: Option<i64>,
    pub verify_log_errors: Option<i64>,
    pub verify_window_seconds: Option<i64>,
    pub verify_recommend_rollback: bool,
}

#[derive(Debug, Clone)]
pub struct Deploy {
    pub name: String,
    pub at: i64,
    pub outcome: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewTag {
    pub key: String,
    pub current: String,
    pub latest: String,
}

impl Update {
    /// The stored analysis, or one derived from the older signals so the
    /// page and the policy never show (or decide on) a blank.
    pub fn risk_assessment(&self) -> Assessment {
        match &self.risk_level {
            Some(level) => Assessment {
                score: self.risk_score,
                level: Level::parse(level),
                reasons: self.risk_reasons.clone(),
                findings: self.risk_findings.clone(),
            },
            None => risk::fallback(self.risk.as_deref(), &self.breaking, self.notes_kind.as_deref()),
        }
    }

    /// What the page shows: an update that is over and was never read says nothing about risk.
    pub fn shown_risk(&self) -> Option<Assessment> {
        let assessment = self.risk_assessment();
        let waiting = matches!(self.status.as_str(), "pending" | "held" | "snoozed");
        (waiting || assessment.reasons.first().is_none_or(|r| r != "not_analyzed")).then_some(assessment)
    }

    pub fn set_risk(&mut self, assessment: &Assessment) {
        // A retry that could not read the notes must not erase what was known, whether it
        // was read earlier or derived from the older signals.
        let known = self.risk_assessment();
        let assessment = if assessment.level == Level::Unknown && known.level != Level::Unknown { &known } else { assessment };
        self.risk_score = assessment.score;
        self.risk_level = Some(assessment.level.as_str().to_string());
        self.risk_reasons = assessment.reasons.clone();
        self.risk_findings = assessment.findings.clone();
    }

    /// Waiting for the next run, not for the owner.
    pub fn scheduled(&self) -> bool {
        self.status == "pending" && matches!(self.reason.as_deref(), Some("found on request" | "maturing"))
    }

    /// The new image ran under this service. Until then `applied_at` only says when it was found.
    pub fn applied(&self) -> bool {
        !matches!(self.status.as_str(), "pending" | "held" | "snoozed" | "skipped" | "applying")
            && !matches!(self.reason.as_deref(), Some("apply failed" | "interrupted" | "snooze expired"))
    }

    /// Still to be judged. A time without a verdict marks an update that was
    /// already under watch when verification arrived: it is never judged late.
    pub fn verification_due(&self) -> bool {
        self.verify_verdict.is_none() && self.verify_at.is_none()
    }

    /// Verification recommends going back and it has not happened yet.
    pub fn rollback_recommended(&self) -> bool {
        self.verify_recommend_rollback
            && matches!(self.verify_verdict.as_deref(), Some("degraded" | "failed"))
            && !matches!(self.status.as_str(), "rolled_back" | "superseded" | "done")
    }

    /// Something that happened to a running service (as opposed to waiting, or a finished job).
    pub fn happened(&self) -> bool {
        !matches!(self.status.as_str(), "pending" | "held" | "snoozed" | "skipped" | "done")
            && self.reason.as_deref() != Some("snooze expired")
    }
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub position: i64,
    pub at: i64,
    pub result: String,
    pub restarts: Option<i64>,
    pub health: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Known {
    pub key: String,
    pub image_id: String,
    pub version: Option<String>,
    pub revision: Option<String>,
    pub source: Option<String>,
    pub health: String,
    pub state: String,
    pub image_ref: String,
}

pub(super) const UPDATE_COLUMNS: &str = "id, key, image_ref, from_image, to_image, from_version, to_version, from_revision, \
  to_revision, source, applied_at, detected_at, status, reason, stop_requested, probe_failures, probe_successes, \
  next_checkpoint, decided_at, log_excerpt, notes_url, notes_kind, summary, risk, breaking, brain_error, attempts, \
  origin, target_digest, last_error, to_ref, defer_until, risk_score, risk_level, risk_reasons, risk_findings, \
  verify_verdict, verify_reason, verify_evidence, verify_at, verify_log_errors, verify_window_seconds, \
  verify_recommend_rollback";

pub(super) fn update_row(r: &Row) -> rusqlite::Result<Update> {
    let breaking: Option<String> = r.get(24)?;
    let risk_reasons: Option<String> = r.get(34)?;
    let risk_findings: Option<String> = r.get(35)?;
    let verify_evidence: Option<String> = r.get(38)?;
    Ok(Update {
        id: r.get(0)?, key: r.get(1)?, image_ref: r.get(2)?, from_image: r.get(3)?, to_image: r.get(4)?,
        from_version: r.get(5)?, to_version: r.get(6)?, from_revision: r.get(7)?, to_revision: r.get(8)?,
        source: r.get(9)?, applied_at: r.get(10)?, detected_at: r.get(11)?, status: r.get(12)?, reason: r.get(13)?,
        stop_requested: r.get(14)?, probe_failures: r.get(15)?, probe_successes: r.get(16)?,
        next_checkpoint: r.get(17)?, decided_at: r.get(18)?, log_excerpt: r.get(19)?, notes_url: r.get(20)?,
        notes_kind: r.get(21)?, summary: r.get(22)?, risk: r.get(23)?,
        breaking: breaking.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        brain_error: r.get(25)?, attempts: r.get(26)?, origin: r.get(27)?, target_digest: r.get(28)?, last_error: r.get(29)?,
        to_ref: r.get(30)?, defer_until: r.get(31)?,
        risk_score: r.get(32)?, risk_level: r.get(33)?,
        risk_reasons: risk_reasons.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        risk_findings: risk_findings.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        verify_verdict: r.get(36)?, verify_reason: r.get(37)?,
        verify_evidence: verify_evidence.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        verify_at: r.get(39)?, verify_log_errors: r.get(40)?, verify_window_seconds: r.get(41)?,
        verify_recommend_rollback: r.get(42)?,
    })
}

/// One device's Web Push subscription (RFC 8030): the endpoint and its encryption keys.
#[derive(Debug, Clone)]
pub struct PushSubscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

/// Where a service's notes can be read, as last verified.
#[derive(Debug, Clone)]
pub struct Source {
    pub image_id: String,
    /// `label`, `found`, `none`, `local` (built here) or `pinned` (never moves).
    pub kind: String,
    pub repo: Option<String>,
    pub checked_at: i64,
}

impl Source {
    /// No notes, and none to expect: nothing to fix.
    pub fn not_expected(&self) -> bool {
        matches!(self.kind.as_str(), "local" | "pinned")
    }
}

/// A previous enrichment of the same image digest, reused on a re-check so
/// the notes and the summarizer are not asked twice for the same image.
#[derive(Debug, Clone, Default)]
pub struct CachedRisk {
    pub notes_kind: Option<String>,
    pub notes_url: Option<String>,
    pub summary: Option<String>,
    pub risk: Option<String>,
    pub breaking: Vec<String>,
    pub assessment: Option<Assessment>,
    /// A summarizer actually answered; without it a later brain configuration
    /// must still get its chance instead of reusing a rules-only entry.
    pub summarized: bool,
}
