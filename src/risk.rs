//! Deterministic release-notes risk analysis (#17). Pure text in, explained
//! score out: it works with no summarizer, and the summarizer can only raise
//! it. No notes is `unknown`, never `low`: absence of evidence is not safety.

use serde::{Deserialize, Serialize};

/// One matched line, quoted so the page can show exactly what fired.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable reason code (see `CATEGORIES`), translated by the page.
    pub code: String,
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    /// 0-100, or `None` when the level is `unknown`.
    pub score: Option<i64>,
    /// `low`, `medium`, `high` or `unknown`.
    pub level: String,
    /// Stable reason codes, riskiest first.
    pub reasons: Vec<String>,
    pub findings: Vec<Finding>,
}

impl Assessment {
    fn scored(score: i64, reasons: Vec<String>, findings: Vec<Finding>) -> Self {
        let score = score.clamp(0, 100);
        Assessment { score: Some(score), level: level_of(score).into(), reasons, findings }
    }

    /// No notes to read: explicitly unknown, with the reason named.
    pub fn unknown(reason: &str) -> Self {
        Assessment { score: None, level: "unknown".into(), reasons: vec![reason.into()], findings: Vec::new() }
    }

    /// Same application, repackaged: low, and the reason says why.
    pub fn rebuild() -> Self {
        Assessment::scored(5, vec!["rebuild".into()], Vec::new())
    }

    /// The summarizer may refine upward only. Its `high` or an exact breaking
    /// quote raises the score; a calm opinion never lowers the rules' verdict.
    pub fn with_ai(mut self, ai_risk: Option<&str>, breaking: &[String]) -> Self {
        let mut floor = None;
        if ai_risk == Some("high") {
            floor = Some(80);
            push_reason(&mut self.reasons, "ai_high_risk");
        }
        if !breaking.is_empty() {
            floor = Some(80);
            push_reason(&mut self.reasons, "ai_breaking_quote");
            for quote in breaking.iter().take(4) {
                if !self.findings.iter().any(|f| &f.quote == quote) {
                    self.findings.push(Finding { code: "breaking".into(), quote: quote.clone() });
                }
            }
        }
        if let Some(floor) = floor {
            let score = self.score.unwrap_or(0).max(floor);
            self.score = Some(score);
            self.level = level_of(score).into();
            // An AI-raised unknown is no longer unknown; drop the placeholder.
            self.reasons.retain(|r| r != "no_notes" && r != "not_analyzed");
        }
        self
    }

    /// Digest sort weight: high first, then medium, unknown, low.
    pub fn rank(&self) -> i64 {
        match self.level.as_str() {
            "high" => 0,
            "medium" => 1,
            "unknown" => 2,
            _ => 3,
        }
    }
}

pub fn level_of(score: i64) -> &'static str {
    if score >= 70 {
        "high"
    } else if score >= 35 {
        "medium"
    } else {
        "low"
    }
}

fn push_reason(reasons: &mut Vec<String>, code: &str) {
    if !reasons.iter().any(|r| r == code) {
        reasons.push(code.into());
    }
}

/// What an update recorded before this analysis existed (or without notes)
/// shows and decides with, derived from the signals already stored. Never
/// empty: breaking/high is high, no notes is unknown, a rebuild is low.
pub fn fallback(risk: Option<&str>, breaking: &[String], notes_kind: Option<&str>) -> Assessment {
    if !breaking.is_empty() || risk == Some("high") {
        let findings = breaking.iter().take(4).map(|q| Finding { code: "breaking".into(), quote: q.clone() }).collect();
        return Assessment::scored(80, vec!["breaking".into()], findings);
    }
    match notes_kind {
        Some("rebuild") => Assessment::rebuild(),
        Some("none") | None => Assessment::unknown("no_notes"),
        _ => match risk {
            Some("low") => Assessment::scored(20, vec!["ai_low_risk".into()], Vec::new()),
            Some("none") => Assessment::scored(5, vec!["ai_low_risk".into()], Vec::new()),
            // Notes were found but never analyzed (older row, backend none):
            // say so instead of inventing a score.
            _ => Assessment::unknown("not_analyzed"),
        },
    }
}

struct Category {
    code: &'static str,
    weight: i64,
    patterns: &'static [&'static str],
}

/// Riskiest first. Patterns match accent-folded lowercase text, EN and FR.
const CATEGORIES: &[Category] = &[
    Category {
        code: "breaking",
        weight: 80,
        patterns: &[
            "breaking change", "breaking:", "breaking -", "breaking api", "breaking release",
            "changement cassant", "changements cassants", "rupture de compatibilite",
            "incompatible avec les versions precedentes", "backwards incompatible",
            "backward incompatible", "not backward compatible", "pas retrocompatible",
            "manual action required", "action manuelle requise", "manual intervention required",
            "intervention manuelle requise",
        ],
    },
    Category {
        code: "db_migration",
        weight: 65,
        patterns: &[
            "database migration", "db migration", "schema migration", "data migration",
            "migrate the database", "migrating the database", "irreversible migration",
            "migration de la base", "migration base de donnees", "migration du schema",
            "migration des donnees", "migration irreversible", "alter table",
            "database schema change", "changement de schema de la base",
        ],
    },
    Category {
        code: "removed",
        weight: 60,
        patterns: &[
            "has been removed", "have been removed", "is removed", "are removed",
            "removed support", "dropped support", "no longer supported", "no longer available",
            "support removed", "removed the option", "removed the setting", "removed the api",
            "removed the endpoint", "removed the command", "removed the flag",
            "a ete supprime", "ont ete supprimes", "suppression de l'option",
            "suppression du support", "n'est plus pris en charge", "plus supporte",
            "end of life", "fin de vie",
        ],
    },
    Category {
        code: "config_change",
        weight: 50,
        patterns: &[
            "config change", "configuration change", "config key", "configuration key",
            "renamed the setting", "setting renamed", "option renamed", "renamed option",
            "environment variable", "env var", "new required setting", "required environment",
            "update your config", "update your configuration", "must update your",
            "changement de configuration", "cle de configuration", "variable d'environnement",
            "nouveau reglage requis", "mettez a jour votre configuration",
            "renomme le reglage", "reglage renomme",
        ],
    },
    Category {
        code: "new_permissions",
        weight: 50,
        patterns: &[
            "new permission", "additional permission", "extra permission", "requires permission",
            "new capability", "cap_add", "privileged mode", "elevated privileges",
            "run as root", "runs as root", "nouvelle permission", "permissions supplementaires",
            "privileges eleves", "mode privilegie", "acces root",
        ],
    },
    Category {
        code: "deprecated",
        weight: 35,
        patterns: &[
            "deprecated", "deprecation", "will be removed", "to be removed in",
            "deprecie", "obsolete", "sera supprime", "seront supprimes",
        ],
    },
    Category {
        code: "security_fix",
        weight: 30,
        patterns: &[
            "security fix", "security update", "security release", "cve-", "vulnerability",
            "correctif de securite", "mise a jour de securite", "faille de securite",
            "vulnerabilite",
        ],
    },
    Category {
        code: "feature",
        weight: 15,
        patterns: &[
            "new feature", "introduces", "now supports", "added support",
            "nouvelle fonctionnalite", "ajout du support", "prend maintenant en charge",
        ],
    },
    Category {
        code: "bugfix",
        weight: 10,
        patterns: &[
            "bug fix", "bugfix", "fixed a", "fixed an", "fixed the", "fix:", "fixes ",
            "correctif", "correction de bug", "corrige un", "corrige le", "resolu :",
        ],
    },
];

/// Phrases that cancel a category on the same line ("no breaking changes").
const NEGATIONS: &[&str] = &[
    "no ", "not ", "without ", "non-", "non ", "aucun", "aucune", "pas de ", "sans ",
    "nothing ", "never ",
];

fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ÿ' => 'y',
            other => other,
        })
        .collect()
}

/// A match is negated when a negation sits just before it on the line.
/// "no longer supported" is a removal, not a negation: it is exempt.
fn negated(line: &str, at: usize, pattern: &str) -> bool {
    if pattern.starts_with("no longer") || pattern.contains("plus ") {
        return false;
    }
    let before = &line[..at];
    let window: String = before.chars().rev().take(28).collect::<String>().chars().rev().collect();
    NEGATIONS.iter().any(|n| window.contains(n))
}

fn clean_line(line: &str) -> String {
    let line = line.trim().trim_start_matches(['#', '-', '*', '>', ' ']).trim();
    line.chars().take(300).collect()
}

/// Analyze release notes. `None`/empty is unknown; a version pair only
/// calibrates the no-signal case (a patch release with quiet notes is low).
pub fn analyze(notes: Option<&str>, from_version: Option<&str>, to_version: Option<&str>) -> Assessment {
    let Some(text) = notes.map(str::trim).filter(|t| !t.is_empty()) else {
        return Assessment::unknown("no_notes");
    };
    let mut hits: Vec<(&Category, String)> = Vec::new();
    for category in CATEGORIES {
        for line in text.lines() {
            let folded = fold(line);
            let matched = category.patterns.iter().any(|pattern| {
                folded.match_indices(pattern).any(|(at, _)| !negated(&folded, at, pattern))
            });
            if matched {
                hits.push((category, clean_line(line)));
                break;
            }
        }
    }
    if hits.is_empty() {
        // Notes exist but say nothing the rules recognize. A patch bump is
        // low; anything bigger stays a cautious low, named as unclassified.
        let (score, reason) = if patch_bump(from_version, to_version) {
            (15, "patch_release")
        } else {
            (25, "unclassified_notes")
        };
        return Assessment::scored(score, vec![reason.into()], Vec::new());
    }
    let bugfix_only = hits.iter().all(|(c, _)| c.code == "bugfix");
    let top = hits.iter().map(|(c, _)| c.weight).max().unwrap_or(0);
    // Each extra distinct signal adds a little; bugfix/feature noise does not.
    let extra = hits.iter().filter(|(c, _)| c.weight >= 30 && c.weight < top).count() as i64;
    let mut score = top + (extra * 5).min(15);
    // Bugfix/feature noise does not explain a risky score; drop it then.
    let mut reasons: Vec<String> = hits
        .iter()
        .filter(|(c, _)| top < 30 || c.weight >= 30)
        .map(|(c, _)| c.code.to_string())
        .collect();
    if bugfix_only {
        score = 10;
        reasons = vec!["bugfix_only".into()];
    }
    let findings = hits
        .into_iter()
        .filter(|(c, _)| c.weight >= 30)
        .map(|(c, quote)| Finding { code: c.code.into(), quote })
        .collect();
    Assessment::scored(score, reasons, findings)
}

/// `1.2.3 -> 1.2.4`: only the last number moved.
fn patch_bump(from: Option<&str>, to: Option<&str>) -> bool {
    let numbers = |v: &str| -> Option<Vec<u64>> {
        let bare = v.strip_prefix('v').unwrap_or(v).split(['-', '+']).next()?;
        let parts: Vec<u64> = bare.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        (parts.len() >= 2).then_some(parts)
    };
    match (from.and_then(numbers), to.and_then(numbers)) {
        (Some(a), Some(b)) if a.len() == b.len() && a.len() >= 3 => {
            a[..a.len() - 1] == b[..b.len() - 1] && b[a.len() - 1] > a[a.len() - 1]
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(a: &Assessment) -> Vec<&str> {
        a.reasons.iter().map(String::as_str).collect()
    }

    #[test]
    fn breaking_is_high_and_named_with_its_line() {
        let a = analyze(Some("## 2.0\n- BREAKING: the `listen` key is gone.\n- Faster."), Some("1.9.0"), Some("2.0.0"));
        assert_eq!(a.level, "high");
        assert!(a.score.unwrap() >= 70);
        assert_eq!(codes(&a)[0], "breaking");
        assert!(a.findings[0].quote.contains("BREAKING: the `listen` key is gone."));
    }

    #[test]
    fn french_breaking_is_high() {
        let a = analyze(Some("- Changement cassant : le format des exports change."), None, None);
        assert_eq!(a.level, "high");
        assert_eq!(codes(&a)[0], "breaking");
    }

    #[test]
    fn migration_config_removed_permissions_security_are_detected() {
        let cases = [
            ("- Runs a database migration on first start.", "db_migration"),
            ("- The config key `listen` was renamed; update your config.", "config_change"),
            ("- The legacy API has been removed.", "removed"),
            ("- The old endpoint is deprecated and will be removed in 3.0.", "deprecated"),
            ("- Needs a new permission to read the journal.", "new_permissions"),
            ("- Security fix for CVE-2026-1234.", "security_fix"),
            ("- Migration de la base de données au premier démarrage.", "db_migration"),
            ("- Correctif de sécurité pour une faille de sécurité.", "security_fix"),
        ];
        for (notes, code) in cases {
            let a = analyze(Some(notes), None, None);
            assert!(codes(&a).contains(&code), "{notes} -> {:?}", a.reasons);
            assert!(a.findings.iter().any(|f| f.code == code), "{notes} findings {:?}", a.findings);
        }
    }

    #[test]
    fn a_bugfix_only_patch_is_low_with_its_reason() {
        let a = analyze(Some("- Fixed a crash on empty lists.\n- Bug fix in the exporter."), Some("1.2.3"), Some("1.2.4"));
        assert_eq!(a.level, "low");
        assert_eq!(codes(&a), ["bugfix_only"]);
    }

    #[test]
    fn no_notes_is_unknown_never_low() {
        for notes in [None, Some(""), Some("   \n")] {
            let a = analyze(notes, Some("1.0.0"), Some("1.0.1"));
            assert_eq!((a.level.as_str(), a.score), ("unknown", None));
            assert_eq!(codes(&a), ["no_notes"]);
        }
    }

    #[test]
    fn negations_do_not_fire() {
        for notes in [
            "- No breaking changes in this release.",
            "- Non-breaking internal refactor.",
            "- Aucun changement cassant.",
            "- No database migration required.",
            "- Nothing removed, no new permissions needed.",
        ] {
            let a = analyze(Some(notes), Some("1.2.3"), Some("1.2.4"));
            assert_eq!(a.level, "low", "{notes} -> {:?}", a.reasons);
            assert!(!codes(&a).contains(&"breaking"), "{notes}");
        }
        // But "no longer supported" really is a removal.
        let a = analyze(Some("- The v1 API is no longer supported."), None, None);
        assert!(codes(&a).contains(&"removed"));
    }

    #[test]
    fn quiet_notes_calibrate_on_the_bump() {
        let patch = analyze(Some("- Small improvements."), Some("1.2.3"), Some("1.2.4"));
        assert_eq!((patch.level.as_str(), codes(&patch)), ("low", vec!["patch_release"]));
        let minor = analyze(Some("- Small improvements."), Some("1.2.0"), Some("1.3.0"));
        assert_eq!(codes(&minor), ["unclassified_notes"]);
        assert!(minor.score > patch.score);
    }

    #[test]
    fn combined_signals_add_up() {
        let a = analyze(Some("- Database migration runs at startup.\n- The old API has been removed."), None, None);
        assert_eq!(a.level, "high");
        assert!(a.score.unwrap() > 65);
    }

    #[test]
    fn the_ai_raises_but_never_lowers() {
        let calm = analyze(Some("- Fixed a crash."), Some("1.2.3"), Some("1.2.4"));
        let raised = calm.clone().with_ai(Some("high"), &[]);
        assert_eq!(raised.level, "high");
        assert!(codes(&raised).contains(&"ai_high_risk"));
        let quoted = calm.clone().with_ai(Some("low"), &["Fixed a crash.".into()]);
        assert_eq!(quoted.level, "high");
        assert!(codes(&quoted).contains(&"ai_breaking_quote"));
        let loud = analyze(Some("- BREAKING: everything changes."), None, None);
        let not_lowered = loud.clone().with_ai(Some("none"), &[]);
        assert_eq!(not_lowered.score, loud.score);
        assert_eq!(not_lowered.level, "high");
    }

    #[test]
    fn fallback_derives_from_stored_signals() {
        assert_eq!(fallback(Some("high"), &[], Some("releases")).level, "high");
        assert_eq!(fallback(None, &["BREAKING: x".into()], Some("releases")).level, "high");
        assert_eq!(fallback(None, &[], Some("none")).level, "unknown");
        assert_eq!(fallback(None, &[], None).level, "unknown");
        let rebuild = fallback(Some("none"), &[], Some("rebuild"));
        assert_eq!((rebuild.level.as_str(), codes(&rebuild)), ("low", vec!["rebuild"]));
        assert_eq!(fallback(None, &[], Some("releases")).level, "unknown");
        assert_eq!(Assessment::rebuild().level, "low");
    }
}
