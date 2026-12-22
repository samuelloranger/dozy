//! Release notes from GitHub: the release of the new version, else the commits in between.

use crate::store::Update;
use anyhow::{Result, bail};
use serde_json::Value;

pub struct Notes {
    pub kind: &'static str,
    pub url: String,
    pub text: String,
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

/// Release tags worth asking for. `latest` or `main` are not versions.
pub fn tags(version: &str) -> Vec<String> {
    let mut tags = tags_of(version);
    // Repackaged images add their own build suffix (`1.2.3-r0-ls12`): the project's release is `1.2.3`.
    if let Some((upstream, build)) = version.rsplit_once("-ls")
        && !build.is_empty()
        && build.chars().all(|c| c.is_ascii_digit())
    {
        let upstream = upstream.rsplit_once("-r").map_or(upstream, |(left, _)| left);
        tags.extend(tags_of(upstream));
    }
    tags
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

/// `Ok(None)` means there is nothing to read; an error means try again later.
pub async fn fetch(http: &reqwest::Client, token: Option<&str>, repo: &str, u: &Update) -> Result<Option<Notes>> {
    if let Some(to) = u.to_version.as_deref().filter(|to| u.from_version.as_deref() != Some(to)) {
        for tag in tags(to) {
            if let Some(release) = get(http, token, &format!("{repo}/releases/tags/{tag}")).await? {
                let text = release["body"].as_str().unwrap_or_default().trim().to_string();
                if !text.is_empty() {
                    let url = release["html_url"].as_str().unwrap_or_default().to_string();
                    return Ok(Some(Notes { kind: "release", url, text }));
                }
            }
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
                .filter_map(|c| c["commit"]["message"].as_str()?.lines().next().map(|l| format!("- {l}")))
                .collect()
        })
        .unwrap_or_default();
    if lines.is_empty() {
        return Ok(None);
    }
    let url = comparison["html_url"].as_str().unwrap_or_default().to_string();
    Ok(Some(Notes { kind: "commits", url, text: lines.join("\n") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories() {
        assert_eq!(repo_slug("https://github.com/o/r.git").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("github:o/r").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("https://github.com/o/r/tree/main/x").as_deref(), Some("o/r"));
        assert_eq!(repo_slug("https://gitlab.com/o/r"), None);
        assert_eq!(repo_slug("github:../r"), None);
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
