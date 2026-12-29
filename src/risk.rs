//! Deterministic release-notes risk analysis (#17). Pure text in, explained
//! score out: it works with no summarizer, and the summarizer can only raise
//! it. No notes is `unknown`, never `low`: absence of evidence is not safety.

use serde::{Deserialize, Serialize};

/// Raise it when the rules change: cached readings made by older rules are then redone.
pub const RULES_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Low,
    Medium,
    High,
    Unknown,
}

impl Level {
    pub fn of(score: i64) -> Self {
        match score {
            70.. => Level::High,
            35.. => Level::Medium,
            _ => Level::Low,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Level::Low => "low",
            Level::Medium => "medium",
            Level::High => "high",
            Level::Unknown => "unknown",
        }
    }

    /// What the database holds; anything unreadable is unknown.
    pub fn parse(text: &str) -> Self {
        match text {
            "low" => Level::Low,
            "medium" => Level::Medium,
            "high" => Level::High,
            _ => Level::Unknown,
        }
    }
}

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
    pub level: Level,
    /// Stable reason codes, riskiest first.
    pub reasons: Vec<String>,
    pub findings: Vec<Finding>,
}

impl Assessment {
    fn scored(score: i64, reasons: Vec<String>, findings: Vec<Finding>) -> Self {
        let score = score.clamp(0, 100);
        Assessment { score: Some(score), level: Level::of(score), reasons, findings }
    }

    /// No notes to read: explicitly unknown, with the reason named.
    pub fn unknown(reason: &str) -> Self {
        Assessment { score: None, level: Level::Unknown, reasons: vec![reason.into()], findings: Vec::new() }
    }

    /// Same application, repackaged: low, and the reason says why.
    pub fn rebuild() -> Self {
        Assessment::scored(5, vec!["rebuild".into()], Vec::new())
    }

    /// The summarizer may refine upward only. Its `high` or an exact breaking
    /// quote raises the score; a calm opinion never lowers the rules' verdict.
    pub fn with_ai(mut self, ai_risk: Option<&str>, breaking: &[String]) -> Self {
        let mut reasons: Vec<String> = Vec::new();
        if ai_risk == Some("high") {
            reasons.push("ai_high_risk".into());
        }
        if !breaking.is_empty() {
            reasons.push("ai_breaking_quote".into());
            for quote in breaking.iter().take(4) {
                if !self.findings.iter().any(|f| &f.quote == quote) {
                    self.findings.push(Finding { code: "breaking".into(), quote: quote.clone() });
                }
            }
        }
        if !reasons.is_empty() {
            // The summarizer's reason explains the score now; "bug fixes only" would not.
            reasons.extend(self.reasons.into_iter().filter(|code| weight(code) >= SIGNIFICANT));
            let score = self.score.unwrap_or(0).max(AI_FLOOR);
            self.reasons = reasons;
            self.score = Some(score);
            self.level = Level::of(score);
        }
        self
    }

    /// Digest sort weight: high first, then medium, unknown, low.
    pub fn rank(&self) -> i64 {
        match self.level {
            Level::High => 0,
            Level::Medium => 1,
            Level::Unknown => 2,
            Level::Low => 3,
        }
    }
}

/// What an update recorded without a reading shows and decides with, from the
/// signals already stored.
pub fn fallback(risk: Option<&str>, breaking: &[String], notes_kind: Option<&str>) -> Assessment {
    if !breaking.is_empty() || risk == Some("high") {
        let findings = breaking.iter().take(4).map(|q| Finding { code: "breaking".into(), quote: q.clone() }).collect();
        return Assessment::scored(AI_FLOOR, vec!["breaking".into()], findings);
    }
    match notes_kind {
        Some("rebuild") => Assessment::rebuild(),
        Some("none") => Assessment::unknown("no_notes"),
        // Not read yet, or read before these rules existed: say so instead of guessing.
        _ => Assessment::unknown("not_analyzed"),
    }
}

/// The score a summarizer's alarm is worth.
const AI_FLOOR: i64 = 80;
/// Categories from this weight up explain a score; below it they are background.
const SIGNIFICANT: i64 = 30;
const QUOTES_PER_CATEGORY: usize = 3;
const QUOTES_IN_ALL: usize = 8;

struct Category {
    code: &'static str,
    weight: i64,
    /// What a section title or a line prefix ("Removed:") says on its own.
    labels: &'static [&'static str],
    /// Words that mean it anywhere in a line.
    phrases: &'static [&'static str],
}

fn weight(code: &str) -> i64 {
    CATEGORIES.iter().find(|c| c.code == code).map_or(0, |c| c.weight)
}

/// Riskiest first. Labels and phrases match accent-folded lowercase text, EN and FR.
const CATEGORIES: &[Category] = &[
    Category {
        code: "breaking",
        weight: 80,
        labels: &[
            "breaking", "breaking changes", "breaking change", "ruptures de compatibilite",
            "rupture de compatibilite", "changements cassants", "changement cassant",
            "changements incompatibles", "action required", "manual action required",
        ],
        phrases: &[
            "breaking change", "breaking api", "breaking release", "changement cassant",
            "changements cassants", "rupture de compatibilite", "ruptures de compatibilite",
            "changement incompatible", "changements incompatibles",
            "incompatible avec les versions precedentes", "backwards incompatible",
            "backward incompatible", "not backward compatible", "pas retrocompatible",
            "manual action required", "action manuelle requise", "manual intervention required",
            "intervention manuelle requise",
        ],
    },
    Category {
        code: "db_migration",
        weight: 65,
        labels: &["migration", "migrations", "database migration", "database migrations", "database changes"],
        phrases: &[
            "database migration", "db migration", "schema migration", "data migration",
            "migrate the database", "migrating the database", "irreversible migration",
            "migration required", "requires a migration", "migration requise",
            "necessite une migration", "migration de la base", "migration base de donnees",
            "migration du schema", "migration des donnees", "migration irreversible",
            "alter table", "database schema change", "changement de schema de la base",
        ],
    },
    Category {
        code: "removed",
        weight: 60,
        labels: &["removed", "removals", "removal", "supprime", "suppressions"],
        phrases: &[
            "has been removed", "have been removed", "is removed", "are removed",
            "removed support", "dropped support", "drop support", "drops support",
            "dropping support", "remove support", "removes support", "no longer supported",
            "no longer available", "support removed", "removed the option", "removed the setting",
            "removed the api", "removed the endpoint", "removed the command", "removed the flag",
            "a ete supprime", "ont ete supprimes", "suppression de l'option",
            "suppression du support", "n'est plus pris en charge", "n'est plus supporte",
            "plus supporte", "end of life", "fin de vie",
        ],
    },
    Category {
        code: "config_change",
        weight: 50,
        labels: &["configuration changes", "config changes", "changements de configuration"],
        phrases: &[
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
        labels: &["permissions", "new permissions", "nouvelles permissions"],
        phrases: &[
            "new permission", "additional permission", "extra permission", "requires permission",
            "new capability", "cap_add", "privileged mode", "elevated privileges",
            "run as root", "runs as root", "nouvelle permission", "permissions supplementaires",
            "privileges eleves", "mode privilegie", "acces root",
        ],
    },
    Category {
        code: "deprecated",
        weight: 35,
        labels: &["deprecated", "deprecations", "deprecation", "deprecie", "obsolete"],
        phrases: &[
            "deprecated", "deprecation", "will be removed", "to be removed in",
            "deprecie", "obsolete", "sera supprime", "seront supprimes",
        ],
    },
    Category {
        code: "security_fix",
        weight: 30,
        labels: &["security", "security fixes", "security updates", "securite", "correctifs de securite"],
        phrases: &[
            "security fix", "security update", "security release", "cve-", "vulnerability",
            "vulnerabilities", "correctif de securite", "mise a jour de securite",
            "faille de securite", "vulnerabilite",
        ],
    },
    Category {
        code: "feature",
        weight: 15,
        labels: &["features", "new features", "added", "nouveautes"],
        phrases: &[
            "new feature", "introduces", "now supports", "added support",
            "nouvelle fonctionnalite", "ajout du support", "prend maintenant en charge",
        ],
    },
    Category {
        code: "bugfix",
        weight: 10,
        labels: &["bug fixes", "fixes", "fixed", "corrections", "correctifs"],
        phrases: &[
            "bug fix", "bugfix", "fixed a", "fixed an", "fixed the", "fix:", "fixes",
            "correctif", "correction de bug", "corrige un", "corrige le", "resolu :",
        ],
    },
];

fn category_index(code: &str) -> usize {
    CATEGORIES.iter().position(|c| c.code == code).unwrap_or(0)
}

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
            '’' | '‘' => '\'',
            other => other,
        })
        .collect()
}

/// Only letters, digits and single spaces: what a title says, emoji and punctuation aside.
fn words_of(folded: &str) -> String {
    folded.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// "None", "N/A", "-": a section or a label that says there is nothing.
fn says_nothing(folded: &str) -> bool {
    matches!(words_of(folded).as_str(), "" | "none" | "n a" | "na" | "nothing" | "aucun" | "aucune" | "rien" | "neant")
}

/// The words just before a match, in the same clause, that turn it around.
fn negated_before(before: &str) -> bool {
    let clause = before.rsplit(['.', ';', ':', '!', '?', ',', '(', '—']).next().unwrap_or("");
    let clause = clause.rsplit(" but ").next().unwrap_or("");
    let clause = clause.rsplit(" mais ").next().unwrap_or("");
    let words: Vec<&str> = clause.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let near = &words[words.len().saturating_sub(3)..];
    if near.windows(2).any(|w| w == ["no", "longer"]) {
        return false;
    }
    near.iter().any(|w| matches!(*w, "no" | "not" | "without" | "non" | "aucun" | "aucune" | "sans" | "never" | "nothing"))
        || near.windows(2).any(|w| w == ["pas", "de"])
}

/// The phrase as whole words (a plural is allowed), not turned around.
fn mentions(line: &str, phrase: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    line.match_indices(phrase).any(|(at, _)| {
        let rest = &line[at + phrase.len()..];
        let starts = edge(line[..at].chars().next_back());
        let ends = !phrase.ends_with(char::is_alphanumeric)
            || edge(rest.chars().next())
            || ["s", "es"].iter().any(|s| rest.strip_prefix(s).is_some_and(|r| edge(r.chars().next())));
        // "Breaking changes: none"
        let denied = rest
            .trim_start_matches(['s', ' '])
            .strip_prefix([':', '-'])
            .is_some_and(says_nothing);
        starts && ends && !denied && !negated_before(&line[..at])
    })
}

/// Notes without what nobody reads: HTML comments and fenced code.
fn visible(text: &str) -> String {
    let mut rest = text;
    let mut uncommented = String::new();
    while let Some(start) = rest.find("<!--") {
        uncommented.push_str(&rest[..start]);
        rest = rest[start..].find("-->").map_or("", |end| &rest[start + end + 3..]);
    }
    uncommented.push_str(rest);
    let mut fenced = false;
    let mut out = String::new();
    for line in uncommented.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// A line without its list marker, checkbox, quote mark and emphasis.
fn bare(line: &str) -> String {
    let mut text = line.trim().trim_start_matches(['>', ' ']);
    text = text.strip_prefix(['-', '*', '+']).filter(|r| r.starts_with(' ')).unwrap_or(text).trim_start();
    let numbered = text.trim_start_matches(|c: char| c.is_ascii_digit());
    if numbered.len() < text.len() {
        text = numbered.strip_prefix(['.', ')']).unwrap_or(text).trim_start();
    }
    text = ["[ ]", "[x]", "[X]"].iter().find_map(|b| text.strip_prefix(b)).unwrap_or(text).trim_start();
    text.replace("**", "").replace("__", "")
}

/// A markdown heading, a bold line of its own, or a known title ending in a colon.
fn heading(line: &str) -> Option<&str> {
    let line = line.trim();
    let hashes = line.trim_start_matches('#');
    if hashes.len() < line.len() && hashes.starts_with(' ') {
        return Some(hashes.trim());
    }
    let title = line.strip_suffix(':').unwrap_or(line);
    if let Some(inner) = title.strip_prefix("**").and_then(|t| t.strip_suffix("**")) {
        return Some(inner.trim_end_matches(':'));
    }
    (line.ends_with(':') && section_of(title).is_some()).then_some(title)
}

/// The category a section title announces: "⚠️ Breaking Changes in 2.0".
fn section_of(title: &str) -> Option<usize> {
    let words = words_of(&fold(title));
    CATEGORIES.iter().position(|c| {
        c.labels.iter().any(|l| words == *l || words.strip_prefix(l).is_some_and(|rest| rest.starts_with(' ')))
    })
}

/// "BREAKING:", "[BREAKING]", "Removed: …", "feat!: …" at the start of a line.
fn prefix_of(folded: &str) -> Option<(usize, &str)> {
    let (label, rest) = match folded.strip_prefix('[') {
        Some(inner) => inner.split_once(']')?,
        None => folded.split_once(':')?,
    };
    // A conventional commit marked as breaking: `type!:` or `type(scope)!:`.
    if label.ends_with('!') && !label.contains(' ') {
        return Some((category_index("breaking"), rest));
    }
    let words = words_of(label);
    CATEGORIES.iter().position(|c| c.labels.contains(&words.as_str())).map(|i| (i, rest))
}

/// "Removed the `--x` flag": a changelog entry about something that is gone.
fn removal_entry(folded: &str) -> bool {
    let entry = ["removed ", "removes ", "remove "].iter().any(|v| folded.starts_with(v));
    entry && ["`", " flag", " option", " setting", " endpoint", " api", " command", " variable", " support"].iter().any(|w| folded.contains(w))
}

struct Reading {
    /// The quoted lines of each category, in the order of `CATEGORIES`.
    hits: Vec<Vec<String>>,
    /// Whether anything besides titles, links and "none" was written.
    has_content: bool,
}

fn read(text: &str) -> Reading {
    let mut reading = Reading { hits: vec![Vec::new(); CATEGORIES.len()], has_content: false };
    let mut section = None;
    for line in visible(text).lines() {
        let title = heading(line);
        let line = bare(title.unwrap_or(line));
        let folded = fold(&line);
        if folded.is_empty() {
            continue;
        }
        if let Some(title) = title {
            section = section_of(title);
            // A title that only names its section is not itself an entry.
            if section.is_some_and(|i| CATEGORIES[i].labels.contains(&words_of(&folded).as_str())) {
                continue;
            }
        }
        let link_only = folded.split_whitespace().next_back().is_some_and(|w| w.starts_with("http"))
            && (folded.starts_with("http") || folded.starts_with("full changelog"));
        if link_only || says_nothing(&folded) {
            continue;
        }
        let prefixed = prefix_of(&folded).filter(|(_, rest)| !says_nothing(rest)).map(|(i, _)| i);
        let shouted = line.contains("BREAKING") && mentions(&folded, "breaking");
        let mut matched = false;
        for (i, category) in CATEGORIES.iter().enumerate() {
            let hit = (title.is_none() && section == Some(i))
                || prefixed == Some(i)
                || category.phrases.iter().any(|p| mentions(&folded, p))
                || (category.code == "breaking" && shouted)
                || (category.code == "removed" && removal_entry(&folded));
            if hit {
                matched = true;
                if reading.hits[i].len() < QUOTES_PER_CATEGORY {
                    reading.hits[i].push(line.chars().take(300).collect());
                }
            }
        }
        reading.has_content |= matched || title.is_none();
    }
    reading
}

/// Analyze release notes. Nothing written is unknown; a version pair only
/// calibrates the no-signal case (a patch release with quiet notes is low).
pub fn analyze(notes: Option<&str>, from_version: Option<&str>, to_version: Option<&str>) -> Assessment {
    let reading = read(notes.unwrap_or_default());
    if !reading.has_content {
        return Assessment::unknown("no_notes");
    }
    let hits: Vec<(&Category, &Vec<String>)> =
        CATEGORIES.iter().zip(&reading.hits).filter(|(_, quotes)| !quotes.is_empty()).collect();
    let Some(top) = hits.iter().map(|(c, _)| c.weight).max() else {
        // Notes exist but say nothing the rules recognize. A patch bump is
        // low; anything bigger stays a cautious low, named as unclassified.
        let (score, reason) =
            if patch_bump(from_version, to_version) { (15, "patch_release") } else { (25, "unclassified_notes") };
        return Assessment::scored(score, vec![reason.into()], Vec::new());
    };
    if hits.iter().all(|(c, _)| c.code == "bugfix") {
        return Assessment::scored(10, vec!["bugfix_only".into()], Vec::new());
    }
    // Each extra distinct signal adds a little; bugfix and feature noise does not.
    let extra = hits.iter().filter(|(c, _)| c.weight >= SIGNIFICANT && c.weight < top).count() as i64;
    let reasons = hits
        .iter()
        .filter(|(c, _)| top < SIGNIFICANT || c.weight >= SIGNIFICANT)
        .map(|(c, _)| c.code.to_string())
        .collect();
    let mut findings: Vec<Finding> = Vec::new();
    for (category, quotes) in hits.iter().filter(|(c, _)| c.weight >= SIGNIFICANT) {
        for quote in quotes.iter() {
            if findings.len() < QUOTES_IN_ALL && !findings.iter().any(|f| &f.quote == quote) {
                findings.push(Finding { code: category.code.into(), quote: quote.clone() });
            }
        }
    }
    Assessment::scored(top + (extra * 5).min(15), reasons, findings)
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
        assert_eq!(a.level, Level::High);
        assert!(a.score.unwrap() >= 70);
        assert_eq!(codes(&a)[0], "breaking");
        assert!(a.findings[0].quote.contains("BREAKING: the `listen` key is gone."));
    }

    #[test]
    fn french_breaking_is_high() {
        let a = analyze(Some("- Changement cassant : le format des exports change."), None, None);
        assert_eq!(a.level, Level::High);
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
        assert_eq!(a.level, Level::Low);
        assert_eq!(codes(&a), ["bugfix_only"]);
    }

    #[test]
    fn no_notes_is_unknown_never_low() {
        for notes in [None, Some(""), Some("   \n")] {
            let a = analyze(notes, Some("1.0.0"), Some("1.0.1"));
            assert_eq!((a.level, a.score), (Level::Unknown, None));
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
            assert_eq!(a.level, Level::Low, "{notes} -> {:?}", a.reasons);
            assert!(!codes(&a).contains(&"breaking"), "{notes}");
        }
        // But "no longer supported" really is a removal.
        let a = analyze(Some("- The v1 API is no longer supported."), None, None);
        assert!(codes(&a).contains(&"removed"));
    }

    #[test]
    fn quiet_notes_calibrate_on_the_bump() {
        let patch = analyze(Some("- Small improvements."), Some("1.2.3"), Some("1.2.4"));
        assert_eq!((patch.level, codes(&patch)), (Level::Low, vec!["patch_release"]));
        let minor = analyze(Some("- Small improvements."), Some("1.2.0"), Some("1.3.0"));
        assert_eq!(codes(&minor), ["unclassified_notes"]);
        assert!(minor.score > patch.score);
    }

    #[test]
    fn combined_signals_add_up() {
        let a = analyze(Some("- Database migration runs at startup.\n- The old API has been removed."), None, None);
        assert_eq!(a.level, Level::High);
        assert!(a.score.unwrap() > 65);
    }

    #[test]
    fn the_ai_raises_but_never_lowers() {
        let calm = analyze(Some("- Fixed a crash."), Some("1.2.3"), Some("1.2.4"));
        let raised = calm.clone().with_ai(Some("high"), &[]);
        assert_eq!(raised.level, Level::High);
        assert!(codes(&raised).contains(&"ai_high_risk"));
        let quoted = calm.clone().with_ai(Some("low"), &["Fixed a crash.".into()]);
        assert_eq!(quoted.level, Level::High);
        assert!(codes(&quoted).contains(&"ai_breaking_quote"));
        let loud = analyze(Some("- BREAKING: everything changes."), None, None);
        let not_lowered = loud.clone().with_ai(Some("none"), &[]);
        assert_eq!(not_lowered.score, loud.score);
        assert_eq!(not_lowered.level, Level::High);
    }

    #[test]
    fn fallback_derives_from_stored_signals() {
        assert_eq!(fallback(Some("high"), &[], Some("releases")).level, Level::High);
        assert_eq!(fallback(None, &["BREAKING: x".into()], Some("releases")).level, Level::High);
        assert_eq!(codes(&fallback(None, &[], Some("none"))), ["no_notes"]);
        assert_eq!(codes(&fallback(None, &[], None)), ["not_analyzed"]);
        let rebuild = fallback(Some("none"), &[], Some("rebuild"));
        assert_eq!((rebuild.level, codes(&rebuild)), (Level::Low, vec!["rebuild"]));
        assert_eq!(Assessment::rebuild().level, Level::Low);
    }

    /// The category each of these notes must be read as, whatever its layout.
    #[test]
    fn common_layouts_are_read() {
        for (notes, code) in [
            ("### Breaking\n- The `listen` key moved.", "breaking"),
            ("## ⚠️ Breaking Changes in 2.0\n\n* The CLI takes new arguments.", "breaking"),
            ("**BREAKING**: the API changed.", "breaking"),
            ("- [BREAKING] the API changed.", "breaking"),
            ("- feat!: new storage format", "breaking"),
            ("- refactor(api)!: rename routes", "breaking"),
            ("- BREAKING CHANGE: the token format", "breaking"),
            ("## Ruptures de compatibilité\n- Le format change.", "breaking"),
            ("Changements incompatibles :\n- Le format change.", "breaking"),
            ("### Removed\n- The legacy theme.", "removed"),
            ("- Removed: the legacy theme", "removed"),
            ("- Drop support for PostgreSQL 12.", "removed"),
            ("- Removed the `--legacy` flag.", "removed"),
            ("- Le format v1 n’est plus pris en charge.", "removed"),
            ("- Nouvelle variable d’environnement requise.", "config_change"),
            ("- Migration required before starting.", "db_migration"),
            ("### Security\n- Tighten the session cookie.", "security_fix"),
            ("We can not keep compatibility: breaking change", "breaking"),
            ("Do not skip this: database migration required", "db_migration"),
            ("We no longer ship the shim: breaking change", "breaking"),
            ("Arduino support has been removed", "removed"),
            ("Not only a new UI but a breaking change", "breaking"),
        ] {
            let a = analyze(Some(notes), Some("1.2.3"), Some("1.2.4"));
            assert!(codes(&a).contains(&code), "{notes:?} -> {:?}", a.reasons);
            assert!(a.findings.iter().any(|f| f.code == code), "{notes:?} findings {:?}", a.findings);
        }
    }

    #[test]
    fn what_says_there_is_nothing_does_not_fire() {
        for notes in [
            "Breaking Changes: none",
            "## Breaking Changes\n\nNone.\n\n## Fixes\n- A crash.",
            "Changements cassants : aucun",
            "<!-- List any BREAKING CHANGE here -->\n- Tidy up.",
            "```\nBREAKING CHANGE: example\n```\n- Tidy up.",
            "- This removed a duplicated log line.",
            "- Prefixes are now configurable.",
            "- The software removed nothing important.",
        ] {
            let a = analyze(Some(notes), Some("1.2.3"), Some("1.2.4"));
            assert_eq!(a.level, Level::Low, "{notes:?} -> {:?} {:?}", a.reasons, a.findings);
        }
    }

    #[test]
    fn titles_and_links_alone_are_not_notes() {
        for notes in [
            "## Release v1.2.4\n\n## Release v1.2.3",
            "## Release v2\n**Full Changelog**: https://example.test/compare/v1...v2",
            "## What's Changed\n\nNone",
        ] {
            assert_eq!(analyze(Some(notes), None, None).level, Level::Unknown, "{notes:?}");
        }
    }

    #[test]
    fn several_breaking_changes_are_all_named() {
        let a = analyze(Some("## Breaking Changes\n- A goes.\n- B goes.\n- C goes."), None, None);
        let quotes: Vec<&str> = a.findings.iter().map(|f| f.quote.as_str()).collect();
        assert_eq!(quotes, ["A goes.", "B goes.", "C goes."]);
    }

    #[test]
    fn a_summarizer_alarm_is_the_reason_shown() {
        let raised = analyze(Some("- Fixed a crash."), None, None).with_ai(Some("high"), &[]);
        assert_eq!(codes(&raised), ["ai_high_risk"]);
    }

    #[test]
    fn huge_and_multibyte_notes_are_handled() {
        let notes = "é’🎉 ".repeat(100_000) + "\n- breaking change 🎉";
        assert_eq!(analyze(Some(&notes), None, None).level, Level::High);
    }

    /// The page translates these codes: none may be missing from its list.
    #[test]
    fn the_page_knows_every_reason_code() {
        let page = include_str!("../web/src/lib/risk-codes.js");
        let others = ["bugfix_only", "patch_release", "unclassified_notes", "no_notes", "notes_unavailable", "not_analyzed", "rebuild", "ai_high_risk", "ai_breaking_quote"];
        for code in CATEGORIES.iter().map(|c| c.code).chain(others) {
            assert!(page.contains(&format!("'{code}'")), "{code} is missing from risk-codes.js");
        }
    }
}
