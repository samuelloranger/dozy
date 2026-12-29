//! Release notes from GitHub: every release between the two versions, else the commits.
//! When the image labels say nothing, the project is looked up from the image name, and only
//! accepted if it really has a release for that version.

use crate::store::Update;
use crate::version::Version;
use anyhow::{Result, bail};
use serde_json::Value;

pub struct Notes {
    pub kind: &'static str,
    pub url: String,
    /// What the summarizer reads: trimmed, and long releases reordered.
    pub text: String,
    /// Each release as written, for the rules.
    pub releases: Vec<String>,
}

/// `owner/repo` from an image source label or a `github:owner/repo` setting.
pub fn repo_slug(source: &str) -> Option<String> {
    let rest = source
        .strip_prefix("github:")
        .or_else(|| source.split_once("github.com/").map(|(_, rest)| rest))
        .or_else(|| source.split_once("github.com:").map(|(_, rest)| rest))?;
    let mut parts = rest.split(['/', '#', '?']);
    let owner = parts.next()?;
    let repo = parts.next()?.trim_end_matches(".git");
    let safe = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (safe(owner) && safe(repo) && owner != ".." && repo != "..").then(|| format!("{owner}/{repo}"))
}

/// Projects that could be behind an image, best guess first. A packaging repository
/// (`docker-something`) goes last: its notes are about the wrapper.
pub fn candidates(image_ref: &str, source_label: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    let label = source_label.and_then(repo_slug);
    let packaging = label.as_deref().is_some_and(|l| l.split('/').nth(1).is_some_and(|r| r.starts_with("docker-")));
    if !packaging {
        found.extend(label.clone());
    }
    if let Some(reference) = crate::registry::parse(image_ref)
        && !reference.host.starts_with("localhost")
        && let Some((owner, name)) = reference.repository.split_once('/')
        && !name.contains('/')
    {
        let slug = match owner {
            "library" | "linuxserver" => format!("{name}/{name}"),
            _ => format!("{owner}/{name}"),
        };
        found.extend(repo_slug(&format!("github:{slug}")));
    }
    if packaging {
        found.extend(label);
    }
    found.dedup();
    found
}

/// Release tags worth asking for. `latest` or `main` are not versions.
pub fn tags(version: &str) -> Vec<String> {
    let mut tags = tags_of(version);
    // Repackaged images add their own build suffix (`1.2.3-r0-ls12`): the project's release is `1.2.3`.
    if let Some(app) = upstream(version) {
        tags.extend(tags_of(app));
    }
    tags
}

/// The application version inside a repackaged one (`4.1.5-r0-ls376` is `4.1.5`).
fn upstream(version: &str) -> Option<&str> {
    let (left, build) = version.rsplit_once("-ls")?;
    let repackaged = !build.is_empty() && build.chars().all(|c| c.is_ascii_digit());
    repackaged.then(|| left.rsplit_once("-r").map_or(left, |(app, _)| app))
}

/// The same application, wrapped again: upstream's notes would describe nothing new.
pub fn rebuild<'a>(from: Option<&str>, to: Option<&'a str>) -> Option<&'a str> {
    let to = to.and_then(upstream)?;
    (from.and_then(upstream) == Some(to)).then_some(to)
}

fn tags_of(version: &str) -> Vec<String> {
    let bare = version.strip_prefix('v').unwrap_or(version);
    let safe = version.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    if !safe || !bare.starts_with(|c: char| c.is_ascii_digit()) {
        return Vec::new();
    }
    let mut tags = vec![version.to_string(), format!("v{bare}"), bare.to_string()];
    tags.dedup();
    if tags.len() == 3 && tags[0] == tags[2] {
        tags.pop();
    }
    tags
}

/// Lines a reader must not miss, kept first when a release is too long.
fn alarming(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    ["break", "migrat", "remov", "deprecat", "renam", "no longer", "requires", "⚠"].iter().any(|w| line.contains(w))
}

fn shorten(body: &str, budget: usize) -> String {
    if body.chars().count() <= budget {
        return body.to_string();
    }
    let important: Vec<&str> = body.lines().filter(|l| alarming(l)).collect();
    let rest = body.lines().filter(|l| !alarming(l));
    let ordered = important.into_iter().chain(rest).collect::<Vec<_>>().join("\n");
    format!("{}\n[…]", ordered.chars().take(budget).collect::<String>())
}

/// The releases after `from` up to `to`, newest first. Empty when the versions are not numbers
/// or nothing matches; the second value says whether the list reaches back to `from`.
pub fn between(releases: &[Value], from: &str, to: &str) -> (Vec<(String, String)>, bool) {
    let (Some(from), Some(to)) = (Version::parse(from), Version::parse(to)) else { return (Vec::new(), false) };
    let mut reaches_back = false;
    let mut picked: Vec<(Vec<u64>, String, String)> = releases
        .iter()
        .filter(|r| r["prerelease"] != true && r["draft"] != true)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag)?;
            if version.numbers <= from.numbers {
                reaches_back = true;
                return None;
            }
            (version.numbers <= to.numbers)
                .then(|| (version.numbers, tag.to_string(), r["body"].as_str().unwrap_or_default().trim().to_string()))
        })
        .collect();
    picked.sort_by(|a, b| b.0.cmp(&a.0));
    (picked.into_iter().map(|(_, tag, body)| (tag, body)).collect(), reaches_back)
}

fn join(releases: &[(String, String)], reaches_back: bool) -> String {
    // shortcut: 40 000 characters shared between releases; the summarizer cuts again if its own limit is lower.
    let budget = 40_000 / releases.len().max(1);
    let mut text = releases
        .iter()
        .map(|(tag, body)| format!("## Release {tag}\n{}", shorten(body, budget.max(400))))
        .collect::<Vec<_>>()
        .join("\n\n");
    if !reaches_back {
        text.push_str("\n\n[Older releases in this range were not listed: the history is incomplete.]");
    }
    text
}

fn commit_id(text: &str) -> bool {
    text.len() >= 7 && text.len() <= 40 && text.chars().all(|c| c.is_ascii_hexdigit())
}

async fn get(http: &reqwest::Client, token: Option<&str>, path: &str) -> Result<Option<Value>> {
    let mut request = http
        .get(format!("https://api.github.com/repos/{path}"))
        .header("user-agent", "dozy")
        .header("accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(20));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await?;
    match response.status().as_u16() {
        200 => Ok(Some(response.json().await?)),
        404 | 422 => Ok(None),
        status => bail!("GitHub answered {status}"),
    }
}

async fn release_of(http: &reqwest::Client, token: Option<&str>, repo: &str, version: &str) -> Result<Option<Value>> {
    for tag in tags(version) {
        if let Some(release) = get(http, token, &format!("{repo}/releases/tags/{tag}")).await? {
            return Ok(Some(release));
        }
    }
    Ok(None)
}

/// The repository guessed from the image name that really has a release for one of `versions`.
pub async fn discover(
    http: &reqwest::Client,
    token: Option<&str>,
    image_ref: &str,
    versions: &[&str],
) -> Result<Option<String>> {
    for repo in candidates(image_ref, None) {
        for version in versions {
            if release_of(http, token, &repo, version).await?.is_some() {
                return Ok(Some(repo));
            }
        }
    }
    Ok(None)
}

/// Notes for one repository. `Ok(None)` means there is nothing to read there.
async fn from_repo(http: &reqwest::Client, token: Option<&str>, repo: &str, u: &Update) -> Result<Option<Notes>> {
    if let Some(to) = u.to_version.as_deref().filter(|to| u.from_version.as_deref() != Some(to))
        && let Some(release) = release_of(http, token, repo, to).await?
    {
        let url = release["html_url"].as_str().unwrap_or_default().to_string();
        if let Some(from) = u.from_version.as_deref() {
            let list = get(http, token, &format!("{repo}/releases?per_page=100")).await?;
            let list = list.as_ref().and_then(|l| l.as_array()).cloned().unwrap_or_default();
            let (releases, reaches_back) = between(&list, from, to);
            if releases.len() > 1 {
                let text = join(&releases, reaches_back);
                let releases = releases.into_iter().map(|(_, body)| body).collect();
                return Ok(Some(Notes { kind: "releases", url, text, releases }));
            }
        }
        let text = release["body"].as_str().unwrap_or_default().trim().to_string();
        if !text.is_empty() {
            let releases = vec![text.clone()];
            return Ok(Some(Notes { kind: "release", url, text, releases }));
        }
    }
    let (Some(from), Some(to)) = (u.from_revision.as_deref(), u.to_revision.as_deref()) else {
        return Ok(None);
    };
    if from == to || !commit_id(from) || !commit_id(to) {
        return Ok(None);
    }
    let Some(comparison) = get(http, token, &format!("{repo}/compare/{from}...{to}")).await? else {
        return Ok(None);
    };
    let lines: Vec<String> = comparison["commits"]
        .as_array()
        .map(|commits| {
            commits
                .iter()
                .filter_map(|c| {
                    let message = c["commit"]["message"].as_str()?;
                    let subject = format!("- {}", message.lines().next()?);
                    // The footer that marks a breaking commit is worth as much as its subject.
                    let footers = message.lines().skip(1).filter(|l| l.starts_with("BREAKING")).map(|l| format!("- {l}"));
                    Some(std::iter::once(subject).chain(footers).collect::<Vec<_>>().join("\n"))
                })
                .collect()
        })
        .unwrap_or_default();
    if lines.is_empty() {
        return Ok(None);
    }
    let url = comparison["html_url"].as_str().unwrap_or_default().to_string();
    let text = lines.join("\n");
    Ok(Some(Notes { kind: "commits", url, releases: vec![text.clone()], text }))
}

/// `configured` wins. Otherwise every candidate is tried; a guessed one only counts if it has a
/// release for the new version, so another project's notes are never summarized.
pub async fn fetch(
    http: &reqwest::Client,
    token: Option<&str>,
    configured: Option<&str>,
    u: &Update,
) -> Result<Option<Notes>> {
    if let Some(repo) = configured.and_then(repo_slug) {
        return from_repo(http, token, &repo, u).await;
    }
    let label = u.source.as_deref().and_then(repo_slug);
    for repo in candidates(&u.image_ref, u.source.as_deref()) {
        if label.as_deref() != Some(repo.as_str()) {
            let Some(to) = u.to_version.as_deref() else { continue };
            if release_of(http, token, &repo, to).await?.is_none() {
                continue;
            }
        }
        if let Some(notes) = from_repo(http, token, &repo, u).await? {
            return Ok(Some(notes));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repositories() {
        assert_eq!(repo_slug("https://github.com/o/r.git").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("github:o/r").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("https://github.com/o/r/tree/main/x").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("https://gitlab.com/o/r"), None);
        assert_eq!(repo_slug("github:../r"), None);
    }

    #[test]
    fn the_project_is_guessed_from_the_image_and_wrappers_come_last() {
        assert_eq!(candidates("ghcr.io/o/app:latest", None), ["o/app"]);
        assert_eq!(candidates("redis:7", None), ["redis/redis"]);
        assert_eq!(
            candidates("lscr.io/linuxserver/app:latest", Some("https://github.com/linuxserver/docker-app")),
            ["app/app", "linuxserver/docker-app"]
        );
        assert_eq!(candidates("o/app:1", Some("https://github.com/real/app")), ["real/app", "o/app"]);
    }

    #[test]
    fn every_release_in_the_range_is_read() {
        let release = |tag: &str| json!({"tag_name": tag, "body": format!("notes {tag}")});
        let list = [release("v2.0.0"), release("v1.3.0"), release("v1.2.0"), release("v1.1.0"), release("v2.1.0")];
        let (picked, reaches_back) = between(&list, "1.1.0", "2.0.0");
        assert_eq!(picked.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["v2.0.0", "v1.3.0", "v1.2.0"]);
        assert!(reaches_back);
        assert!(!between(&list[..3], "1.0.0", "2.0.0").1);
        assert!(between(&list, "main", "2.0.0").0.is_empty());
    }

    #[test]
    fn a_rebuild_keeps_the_application_version() {
        assert_eq!(rebuild(Some("4.1.5-r0-ls376"), Some("4.1.5-r0-ls377")), Some("4.1.5"));
        assert_eq!(rebuild(Some("v0.25.242-ls74"), Some("v0.25.257-ls75")), None);
        assert_eq!(rebuild(Some("1.2.3"), Some("1.2.3")), None);
        assert_eq!(rebuild(None, Some("4.1.5-r0-ls377")), None);
    }

    #[test]
    fn alarming_lines_survive_the_cut() {
        let body = format!("{}\nBREAKING: rename your key", "- small fix\n".repeat(100));
        assert!(shorten(&body, 100).contains("BREAKING"));
    }

    #[test]
    fn versions_and_not_versions() {
        assert_eq!(tags("1.2.3"), ["1.2.3", "v1.2.3"]);
        assert_eq!(tags("v1.2"), ["v1.2", "1.2"]);
        assert!(tags("4.1.5-r0-ls376").contains(&"4.1.5".to_string()));
        assert!(tags("v0.25.242-ls74").contains(&"v0.25.242".to_string()));
        assert!(tags("latest").is_empty());
        assert!(tags("main").is_empty());
        assert!(tags("1/../x").is_empty());
    }
}
