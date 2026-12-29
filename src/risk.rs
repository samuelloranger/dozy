//! Deterministic release-notes risk analysis (#17). Pure text in, explained
//! score out: it works with no summarizer, and the summarizer can only raise
//! it. No notes is `unknown`, never `low`: absence of evidence is not safety.

use serde::{Deserialize, Serialize};

/// Raise it when the rules change: cached readings made by older rules are then redone.
pub const RULES_VERSION: u32 = 4;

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
            "intervention manuelle requise", "may be breaking", "potentially breaking",
        ],
    },
    Category {
        code: "db_migration",
        weight: 65,
        labels: &["migrations", "database migration", "database migrations", "database changes"],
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
        labels: &["removed", "removals", "removal", "supprime", "supprimes", "supprimees", "suppressions"],
        phrases: &[
            "has been removed", "have been removed",
            "removed support", "dropped support", "drop support", "drops support",
            "dropping support", "remove support", "removes support", "no longer supported",
            "no longer available", "support removed", "removed the option", "removed the setting",
            "removed the api", "removed the endpoint", "removed the command", "removed the flag",
            "a ete supprime", "ont ete supprime", "sera supprime", "seront supprime", "suppression de l'option",
            "suppression du support", "n'est plus pris en charge", "n'est plus prise en charge", "n'est plus supporte",
            "plus supporte", "end of life", "fin de vie",
        ],
    },
    Category {
        code: "config_change",
        weight: 50,
        labels: &["configuration changes", "config changes", "changements de configuration", "upgrade notes", "notes de mise a niveau"],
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

/// "None", "N/A", "No": a section or a label that says there is nothing.
fn says_nothing(folded: &str) -> bool {
    matches!(words_of(folded).as_str(), "" | "none" | "n a" | "na" | "no" | "non" | "0" | "nothing" | "aucun" | "aucune" | "rien" | "neant")
}

/// A whole sentence saying there is nothing: "There are no breaking changes in this release."
/// "No more Python 3.8." starts alike and announces the opposite, so what is denied must be named.
fn denial(folded: &str) -> bool {
    let words = words_of(folded);
    let starts = |prefix: &str| words == prefix || words.strip_prefix(prefix).is_some_and(|r| r.starts_with(' '));
    let short = words.split(' ').count() <= 5 && ["none", "nothing", "aucun", "aucune"].iter().any(|p| starts(p));
    let named = ["breaking", "change", "changement", "migration", "cassant", "incompatib", "action"].iter().any(|w| words.contains(w));
    let negative = ["none", "nothing", "no", "there are no", "there is no", "there aren t", "aucun", "aucune", "pas de", "0"];
    !starts("no longer") && (short || (named && negative.iter().any(|p| starts(p))))
}

/// What precedes within the same clause. The dot of "2.0" ends nothing.
fn clause(before: &str) -> &str {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let start = before
        .char_indices()
        .rev()
        .find(|&(at, c)| {
            matches!(c, ';' | ':' | '!' | '?' | ',' | '(' | '—')
                || (c == '.' && !(digit(before[..at].chars().next_back()) && digit(before[at + 1..].chars().next())))
        })
        .map_or(0, |(at, c)| at + c.len_utf8());
    let clause = &before[start..];
    let clause = clause.rsplit(" but ").next().unwrap_or("");
    clause.rsplit(" mais ").next().unwrap_or("")
}

/// The words just before a match, in the same clause, that turn it around.
fn negated_before(before: &str) -> bool {
    let words: Vec<&str> = clause(before)
        .split(|c: char| !c.is_alphanumeric() && c != '.')
        .map(|w| w.trim_matches('.'))
        .filter(|w| !w.is_empty())
        .collect();
    let near = &words[words.len().saturating_sub(5)..];
    if near.windows(2).any(|w| w == ["no", "longer"]) {
        return false;
    }
    let negations = ["no", "not", "without", "non", "aucun", "aucune", "sans", "never", "nothing", "doesn", "don", "isn", "aren", "didn", "wasn"];
    near.iter().any(|w| negations.contains(w))
        || near.windows(2).any(|w| w == ["pas", "de"])
        // "0 breaking changes", but not the zero of a version.
        || near.last().is_some_and(|w| matches!(*w, "0" | "zero"))
}

/// The phrase as whole words (plural and French feminine allowed), not turned around.
fn mentions(line: &str, phrase: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    line.match_indices(phrase).any(|(at, _)| {
        let rest = &line[at + phrase.len()..];
        let starts = edge(line[..at].chars().next_back());
        let ends = !phrase.ends_with(char::is_alphanumeric)
            || edge(rest.chars().next())
            || ["s", "e", "es"].iter().any(|s| rest.strip_prefix(s).is_some_and(|r| edge(r.chars().next())));
        // "Breaking changes: none"
        let denied = rest
            .trim_start_matches(['s', ' '])
            .strip_prefix([':', '-'])
            .is_some_and(|after| !after.trim().is_empty() && says_nothing(after));
        starts && ends && !denied && !negated_before(&line[..at])
    })
}

/// The run of backticks or tildes that opens a code block.
fn fence(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = &line[..line.len() - line.trim_start_matches(mark).len()];
    (run.len() >= 3).then_some(run)
}

/// Notes without what nobody reads: fenced code and HTML comments. Only closed ones are
/// removed: a stray marker must not hide what follows it.
fn visible(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = String::new();
    let mut at = 0;
    while at < lines.len() {
        let closing = fence(lines[at])
            .and_then(|open| lines[at + 1..].iter().position(|l| fence(l).is_some_and(|close| close.starts_with(open))));
        match closing {
            Some(length) => at += length + 2,
            None => {
                kept.push_str(lines[at]);
                kept.push('\n');
                at += 1;
            }
        }
    }
    let mut out = String::new();
    let mut rest = kept.as_str();
    while let Some(start) = rest.find("<!--") {
        let line_start = rest[..start].rfind('\n').map_or(0, |n| n + 1);
        let inline_code = rest[line_start..start].matches('`').count() % 2 == 1;
        match rest[start..].find("-->").filter(|_| !inline_code) {
            Some(end) => {
                out.push_str(&rest[..start]);
                rest = &rest[start + end + 3..];
            }
            None => {
                out.push_str(&rest[..start + 4]);
                rest = &rest[start + 4..];
            }
        }
    }
    out.push_str(rest);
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

/// A markdown heading, a bold line of its own, or a known title ending in a colon, with
/// its depth. Titles without `#` are deeper than any heading.
fn heading(line: &str) -> Option<(usize, &str)> {
    const LOOSE: usize = 7;
    let line = line.trim();
    let hashes = line.trim_start_matches('#');
    if hashes.len() < line.len() && hashes.starts_with(' ') {
        return Some((line.len() - hashes.len(), hashes.trim()));
    }
    let title = line.strip_suffix(':').unwrap_or(line);
    if let Some(inner) = title.strip_prefix("**").and_then(|t| t.strip_suffix("**")) {
        return Some((LOOSE, inner.trim_end_matches(':')));
    }
    (line.ends_with(':') && section_of(title).is_some()).then_some((LOOSE, title))
}

/// Without `:warning:` and the like.
fn without_shortcodes(text: &str) -> String {
    text.split(' ')
        .filter(|w| !(w.len() > 2 && w.starts_with(':') && w.ends_with(':')))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The category a section title announces: "⚠️ Breaking Changes in 2.0", not "Breaking news".
fn section_of(title: &str) -> Option<usize> {
    let words = words_of(&without_shortcodes(&fold(title)));
    let continues = |rest: &str| {
        const GOES_ON: [&str; 13] = ["in", "for", "and", "since", "features", "feature", "apis", "api", "options", "settings", "endpoints", "commands", "fonctionnalites"];
        rest.split(' ').next().is_some_and(|w| GOES_ON.contains(&w))
            || rest.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit())
    };
    CATEGORIES.iter().position(|c| {
        c.labels.iter().any(|l| words == *l || words.strip_prefix(l).and_then(|r| r.strip_prefix(' ')).is_some_and(continues))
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

/// "Removed the `--x` flag", "Dropped Python 3.8 support": something a user may rely on is gone.
fn removal_entry(folded: &str) -> bool {
    const VERBS: [&str; 6] = ["removed", "removes", "remove", "dropped", "drops", "drop"];
    let tidying = ["unused", "unnecessary", "redundant", "dead ", "duplicate", "useless", "stale"];
    let gone = ["--", " flag", " option", " setting", " endpoint", " support", " command", " api"];
    let begins = VERBS.iter().any(|v| folded.strip_prefix(v).is_some_and(|r| r.starts_with(' ')));
    // "will be removed" is a deprecation: nothing is gone yet.
    let later = ["will be removed", "to be removed", "will drop", "will remove"];
    VERBS.iter().any(|v| mentions(folded, v))
        && !later.iter().any(|w| folded.contains(w))

        && !tidying.iter().any(|w| folded.contains(w))
        && (gone.iter().any(|w| folded.contains(w)) || (begins && folded.contains('`')))
}

/// "… is removed on reload" may be about anything: worth showing, not worth holding for.
const LOOSE_REMOVALS: [&str; 2] = ["is removed", "are removed"];
const LOOSE_WEIGHT: i64 = 40;

struct Reading {
    /// The quoted lines of each category, in the order of `CATEGORIES`.
    hits: Vec<Vec<String>>,
    /// Categories seen only through a loose wording.
    loose: Vec<bool>,
    /// Whether anything besides titles, links and "none" was written.
    has_content: bool,
}

impl Reading {
    fn add(&mut self, category: usize, line: &str, loose: bool) {
        let quotes = &mut self.hits[category];
        self.loose[category] = loose && (quotes.is_empty() || self.loose[category]);
        let quote: String = line.chars().take(300).collect();
        if quotes.len() < QUOTES_PER_CATEGORY && !quotes.contains(&quote) {
            quotes.push(quote);
        }
    }

    /// One release's notes: sections never run over into the next one.
    fn read(&mut self, text: &str) {
        // Open titles, outermost first, with the category each announces.
        let mut titles: Vec<(usize, Option<usize>)> = Vec::new();
        // A list item that only names a section, covering the items nested under it.
        let mut list: Option<(usize, usize)> = None;
        let text = visible(text);
        let lines: Vec<&str> = text.lines().collect();
        let depth_of = |line: &str| line.len() - line.trim_start().len();
        for (at, &raw) in lines.iter().enumerate() {
            let title = heading(raw);
            let line = bare(title.map_or(raw, |(_, t)| t));
            // "Drag-and-drop support" drops nothing.
            let folded = without_shortcodes(&fold(&line)).replace("drag-and-drop", "dnd").replace("drag and drop", "dnd");
            if folded.is_empty() {
                continue;
            }
            let indent = depth_of(raw);
            let item = raw.trim_start().starts_with(['-', '*', '+']);
            let has_children = || lines[at + 1..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| depth_of(l) > indent);
            let label = folded.strip_suffix(':').unwrap_or(&folded);
            if list.is_some_and(|(open, _)| indent <= open || title.is_some()) {
                list = None;
            }
            if let Some((depth, title)) = title {
                let section = section_of(title);
                // A bold line that names nothing is a sub-title: it ends no section.
                if section.is_some() || depth < 7 {
                    titles.retain(|(open, _)| *open < depth);
                    titles.push((depth, section));
                }
                // A title that only names its section is not itself an entry.
                if section.is_some_and(|i| CATEGORIES[i].labels.contains(&words_of(&folded).as_str())) {
                    continue;
                }
            } else if let Some(named) = section_of(label)
                .filter(|&i| CATEGORIES[i].labels.contains(&words_of(label).as_str()))
                .filter(|_| folded.ends_with(':') || (item && has_children()))
            {
                list = Some((indent, named));
                continue;
            } else if !item && folded.ends_with(':') {
                // "This release contains breaking changes:" covers what follows it.
                if let Some(i) = CATEGORIES.iter().position(|c| c.phrases.iter().any(|p| mentions(&folded, p))) {
                    titles.retain(|(open, _)| *open < 7);
                    titles.push((7, Some(i)));
                }
            }
            let link_only = folded.split_whitespace().next_back().is_some_and(|w| w.starts_with("http"))
                && (folded.starts_with("http") || folded.starts_with("full changelog"));
            if link_only || says_nothing(&folded) {
                continue;
            }
            let prefixed = prefix_of(&folded).filter(|(_, rest)| !says_nothing(rest)).map(|(i, _)| i);
            let shouted = line.contains("BREAKING") && mentions(&folded, "breaking");
            let denies = denial(&folded);
            let mut matched = false;
            for (i, category) in CATEGORIES.iter().enumerate() {
                let announced = titles.iter().any(|(_, s)| *s == Some(i)) || list.is_some_and(|(_, s)| s == i);
                let said = category.phrases.iter().any(|p| mentions(&folded, p))
                    || (category.code == "breaking" && shouted)
                    || (category.code == "removed" && removal_entry(&folded));
                let loose = category.code == "removed" && LOOSE_REMOVALS.iter().any(|p| mentions(&folded, p));
                if said || (!denies && (prefixed == Some(i) || announced)) {
                    matched = true;
                    self.add(i, &line, false);
                } else if loose {
                    matched = true;
                    self.add(i, &line, true);
                }
            }
            self.has_content |= matched || title.is_none();
        }
    }
}

/// Analyze release notes, each release's text on its own. Nothing written is unknown; a
/// version pair only calibrates the no-signal case (a patch release with quiet notes is low).
pub fn analyze(releases: &[&str], from_version: Option<&str>, to_version: Option<&str>) -> Assessment {
    let mut reading =
        Reading { hits: vec![Vec::new(); CATEGORIES.len()], loose: vec![false; CATEGORIES.len()], has_content: false };
    for release in releases {
        reading.read(release);
    }
    if !reading.has_content {
        return Assessment::unknown("no_notes");
    }
    let weighed = |i: usize| if reading.loose[i] { LOOSE_WEIGHT } else { CATEGORIES[i].weight };
    let hits: Vec<(&Category, i64, &Vec<String>)> = CATEGORIES
        .iter()
        .zip(&reading.hits)
        .enumerate()
        .filter(|(_, (_, quotes))| !quotes.is_empty())
        .map(|(i, (category, quotes))| (category, weighed(i), quotes))
        .collect();
    let Some(top) = hits.iter().map(|(_, weight, _)| *weight).max() else {
        // Notes exist but say nothing the rules recognize. A patch bump is
        // low; anything bigger stays a cautious low, named as unclassified.
        let (score, reason) =
            if patch_bump(from_version, to_version) { (15, "patch_release") } else { (25, "unclassified_notes") };
        return Assessment::scored(score, vec![reason.into()], Vec::new());
    };
    if hits.iter().all(|(c, _, _)| c.code == "bugfix") {
        return Assessment::scored(10, vec!["bugfix_only".into()], Vec::new());
    }
    // Each extra distinct signal adds a little; bugfix and feature noise does not.
    let extra = hits.iter().filter(|(_, weight, _)| *weight >= SIGNIFICANT && *weight < top).count() as i64;
    let reasons = hits
        .iter()
        .filter(|(_, weight, _)| top < SIGNIFICANT || *weight >= SIGNIFICANT)
        .map(|(c, _, _)| c.code.to_string())
        .collect();
    let mut findings: Vec<Finding> = Vec::new();
    for (category, _, quotes) in hits.iter().filter(|(_, weight, _)| *weight >= SIGNIFICANT) {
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
        let a = analyze(&["## 2.0\n- BREAKING: the `listen` key is gone.\n- Faster."], Some("1.9.0"), Some("2.0.0"));
        assert_eq!(a.level, Level::High);
        assert!(a.score.unwrap() >= 70);
        assert_eq!(codes(&a)[0], "breaking");
        assert!(a.findings[0].quote.contains("BREAKING: the `listen` key is gone."));
    }

    #[test]
    fn french_breaking_is_high() {
        let a = analyze(&["- Changement cassant : le format des exports change."], None, None);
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
            let a = analyze(&[notes], None, None);
            assert!(codes(&a).contains(&code), "{notes} -> {:?}", a.reasons);
            assert!(a.findings.iter().any(|f| f.code == code), "{notes} findings {:?}", a.findings);
        }
    }

    #[test]
    fn a_bugfix_only_patch_is_low_with_its_reason() {
        let a = analyze(&["- Fixed a crash on empty lists.\n- Bug fix in the exporter."], Some("1.2.3"), Some("1.2.4"));
        assert_eq!(a.level, Level::Low);
        assert_eq!(codes(&a), ["bugfix_only"]);
    }

    #[test]
    fn no_notes_is_unknown_never_low() {
        for notes in [&[][..], &[""], &["   \n"]] {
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
            let a = analyze(&[notes], Some("1.2.3"), Some("1.2.4"));
            assert_eq!(a.level, Level::Low, "{notes} -> {:?}", a.reasons);
            assert!(!codes(&a).contains(&"breaking"), "{notes}");
        }
        // But "no longer supported" really is a removal.
        let a = analyze(&["- The v1 API is no longer supported."], None, None);
        assert!(codes(&a).contains(&"removed"));
    }

    #[test]
    fn quiet_notes_calibrate_on_the_bump() {
        let patch = analyze(&["- Small improvements."], Some("1.2.3"), Some("1.2.4"));
        assert_eq!((patch.level, codes(&patch)), (Level::Low, vec!["patch_release"]));
        let minor = analyze(&["- Small improvements."], Some("1.2.0"), Some("1.3.0"));
        assert_eq!(codes(&minor), ["unclassified_notes"]);
        assert!(minor.score > patch.score);
    }

    #[test]
    fn combined_signals_add_up() {
        let a = analyze(&["- Database migration runs at startup.\n- The old API has been removed."], None, None);
        assert_eq!(a.level, Level::High);
        assert!(a.score.unwrap() > 65);
    }

    #[test]
    fn the_ai_raises_but_never_lowers() {
        let calm = analyze(&["- Fixed a crash."], Some("1.2.3"), Some("1.2.4"));
        let raised = calm.clone().with_ai(Some("high"), &[]);
        assert_eq!(raised.level, Level::High);
        assert!(codes(&raised).contains(&"ai_high_risk"));
        let quoted = calm.clone().with_ai(Some("low"), &["Fixed a crash.".into()]);
        assert_eq!(quoted.level, Level::High);
        assert!(codes(&quoted).contains(&"ai_breaking_quote"));
        let loud = analyze(&["- BREAKING: everything changes."], None, None);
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
            let a = analyze(&[notes], Some("1.2.3"), Some("1.2.4"));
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
            let a = analyze(&[notes], Some("1.2.3"), Some("1.2.4"));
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
            assert_eq!(analyze(&[notes], None, None).level, Level::Unknown, "{notes:?}");
        }
    }

    #[test]
    fn several_breaking_changes_are_all_named() {
        let a = analyze(&["## Breaking Changes\n- A goes.\n- B goes.\n- C goes."], None, None);
        let quotes: Vec<&str> = a.findings.iter().map(|f| f.quote.as_str()).collect();
        assert_eq!(quotes, ["A goes.", "B goes.", "C goes."]);
    }

    #[test]
    fn a_summarizer_alarm_is_the_reason_shown() {
        let raised = analyze(&["- Fixed a crash."], None, None).with_ai(Some("high"), &[]);
        assert_eq!(codes(&raised), ["ai_high_risk"]);
    }

    #[test]
    fn huge_and_multibyte_notes_are_handled() {
        let notes = "é’🎉 ".repeat(100_000) + "\n- breaking change 🎉";
        assert_eq!(analyze(&[&notes], None, None).level, Level::High);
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

    #[test]
    fn sections_cover_their_subtitles_and_nested_items() {
        for notes in [
            "## Breaking Changes\n### CLI\n- The command takes a path.",
            "## Breaking Changes\n#### The listen key moved",
            "## Breaking changes\n**Docker users**\n- Mount the volume elsewhere.",
            "- **Breaking:**\n  - The listen key moved.",
            "## :boom: Breaking\n- The listen key moved.",
            "## :warning: Breaking changes\n- The listen key moved.",
            "## Fixes\n- A crash.\n\n## Breaking Changes\n- The listen key moved.",
            "- Handle `<!--` in names.\n\n## Breaking Changes\n- The listen key moved.",
            "```\nunclosed example\n\n## Breaking Changes\n- The listen key moved.",
            "````\n```\nquoted\n```\n````\n## Breaking Changes\n- The listen key moved.",
        ] {
            let a = analyze(&[notes], None, None);
            assert_eq!(a.level, Level::High, "{notes:?} -> {:?}", a.reasons);
            assert!(a.findings.iter().any(|f| f.quote.contains("listen key") || f.quote.contains("takes a path") || f.quote.contains("Mount")), "{notes:?} {:?}", a.findings);
        }
    }

    #[test]
    fn each_release_is_read_on_its_own() {
        let a = analyze(&["```\nleft open", "## Breaking Changes\n- The listen key moved."], None, None);
        assert_eq!(a.level, Level::High);
        // A section does not run over into the next release.
        let b = analyze(&["## Breaking Changes\n- The listen key moved.", "- Tidy up."], None, None);
        assert_eq!(b.findings.len(), 1);
    }

    #[test]
    fn denials_stay_quiet() {
        for notes in [
            "## Breaking Changes\n- There are no breaking changes in this release.",
            "## Breaking Changes\nNone in this release.",
            "## Breaking Changes\nNo breaking changes.",
            "## Changements cassants\nAucun changement cassant dans cette version.",
            "- This release doesn't contain breaking changes.",
            "- There are no known or expected breaking changes.",
            "- There are no new features or breaking changes.",
            "- 0 breaking changes.",
            "Breaking changes: No",
            "## Breaking news\n- We have a new logo.",
        ] {
            let a = analyze(&[notes], Some("1.2.3"), Some("1.2.4"));
            assert_eq!(a.level, Level::Low, "{notes:?} -> {:?} {:?}", a.reasons, a.findings);
        }
    }

    #[test]
    fn french_agreements_and_removal_wordings() {
        for notes in [
            "- L'option a été supprimée.",
            "- Les routes ont été supprimées.",
            "- La clé sera supprimée.",
            "- Cette version n'est plus prise en charge.",
            "## Supprimés\n- L'ancien thème.",
            "- Dropped Python 3.8 support",
            "- We removed the legacy `--foo` flag",
            "- This change may be breaking for some setups.",
        ] {
            let a = analyze(&[notes], None, None);
            assert!(codes(&a).iter().any(|c| matches!(*c, "removed" | "deprecated" | "breaking")), "{notes:?} -> {:?}", a.reasons);
        }
    }

    #[test]
    fn loose_removals_show_without_holding() {
        let a = analyze(&["- The temporary file is removed after use."], None, None);
        assert_eq!((a.level, a.score), (Level::Medium, Some(40)));
        let b = analyze(&["- Remove unused `tmpDir` variable.\n- Removed unnecessary API calls."], None, None);
        assert_eq!(b.level, Level::Low, "{:?}", b.findings);
    }

    #[test]
    fn versions_announcements_and_negative_openings_are_not_denials() {
        for notes in [
            "- Version 2.0 introduces breaking changes",
            "- PostgreSQL 12.0 support has been removed",
            "- Python 3.0 is no longer supported",
            "- Immich v2.0 requires a database migration",
            "This release contains breaking changes:\n\n- The listen key moved.",
            "Cette version contient des changements cassants :\n- La clé change.",
            "## Breaking Changes\n- `--no-cache` is now the default.",
            "## Breaking Changes\n- No more Python 3.8.",
            "## Breaking Changes\n- No default password: set `ADMIN_PASSWORD` before starting.",
            "## Removed features\n- The legacy theme.",
            "* BREAKING\n  * The listen key moved.",
        ] {
            let a = analyze(&[notes], Some("1.2.3"), Some("1.2.4"));
            assert!(a.score.is_some_and(|s| s >= 60), "{notes:?} -> {:?} {:?}", a.level, a.reasons);
        }
        let gitea = analyze(&["* BREAKING\n  * The listen key moved."], None, None);
        assert_eq!(gitea.findings[0].quote, "The listen key moved.");
        let drag = analyze(&["- Add drag-and-drop support for images."], None, None);
        assert!(!codes(&drag).contains(&"removed"), "{:?}", drag.reasons);
    }
}
