//! Ask a registry what a tag points to, without downloading the image.

use crate::version::Version;
use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, AUTHORIZATION, LINK, WWW_AUTHENTICATE};
use serde_json::Value;

const MANIFESTS: &str = "application/vnd.oci.image.index.v1+json, \
    application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, \
    application/vnd.docker.distribution.manifest.v2+json";

#[derive(Debug, PartialEq)]
pub struct Reference {
    /// As written in the compose file, without the tag.
    pub name: String,
    pub host: String,
    pub repository: String,
    pub tag: String,
}

/// `nginx`, `ghcr.io/o/r:v1`, `localhost:5000/x:latest`. Digest references are not tags.
pub fn parse(reference: &str) -> Option<Reference> {
    if reference.contains('@') || reference.starts_with("sha256:") {
        return None;
    }
    let slash = reference.rfind('/').map_or(0, |i| i + 1);
    let (name, tag) = match reference[slash..].rfind(':') {
        Some(i) => (&reference[..slash + i], &reference[slash + i + 1..]),
        None => (reference, "latest"),
    };
    let (first, rest) = name.split_once('/').unwrap_or((name, ""));
    let has_host = !rest.is_empty() && (first.contains('.') || first.contains(':') || first == "localhost");
    let (mut host, mut repository) =
        if has_host { (first.to_string(), rest.to_string()) } else { ("docker.io".to_string(), name.to_string()) };
    if host == "docker.io" || host == "index.docker.io" {
        host = "registry-1.docker.io".into();
        if !repository.contains('/') {
            repository = format!("library/{repository}");
        }
    }
    Some(Reference { name: name.into(), host, repository, tag: tag.into() })
}

/// The login `docker login` stored for this registry, if any (already base64 `user:password`).
fn stored_login(host: &str) -> Option<String> {
    let path = std::path::Path::new(&std::env::var_os("HOME")?).join(".docker/config.json");
    let config: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let key = if host == "registry-1.docker.io" { "https://index.docker.io/v1/" } else { host };
    config["auths"][key]["auth"].as_str().map(String::from)
}

async fn send(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    reference: &Reference,
) -> Result<reqwest::Response> {
    let request = |auth: Option<String>| {
        let mut r = http
            .request(method.clone(), url)
            .header(ACCEPT, MANIFESTS)
            .timeout(std::time::Duration::from_secs(20));
        if let Some(auth) = auth {
            r = r.header(AUTHORIZATION, auth);
        }
        r.send()
    };
    let first = request(None).await?;
    if first.status().as_u16() != 401 {
        return Ok(first);
    }
    let challenge = first.headers().get(WWW_AUTHENTICATE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let login = stored_login(&reference.host).map(|a| format!("Basic {a}"));
    let Some(parameters) = challenge.strip_prefix("Bearer ") else {
        return Ok(request(login).await?);
    };
    let field = |name: &str| {
        parameters.split(',').find_map(|p| {
            let (key, value) = p.trim().split_once('=')?;
            (key == name).then(|| value.trim_matches('"').to_string())
        })
    };
    let realm = field("realm").context("registry challenge without realm")?;
    let scope = format!("repository:{}:pull", reference.repository);
    let mut url = reqwest::Url::parse(&realm)?;
    // The stored password only goes to an encrypted token service.
    let secure = url.scheme() == "https";
    url.query_pairs_mut().append_pair("scope", &scope);
    if let Some(service) = field("service") {
        url.query_pairs_mut().append_pair("service", &service);
    }
    let mut token_request = http.get(url).timeout(std::time::Duration::from_secs(20));
    if let Some(login) = login.filter(|_| secure) {
        token_request = token_request.header(AUTHORIZATION, login);
    }
    let body: Value = token_request.send().await?.error_for_status()?.json().await?;
    let token = body["token"].as_str().or(body["access_token"].as_str()).context("no token from the registry")?;
    Ok(request(Some(format!("Bearer {token}"))).await?)
}

fn base(reference: &Reference) -> String {
    let local = reference.host.starts_with("localhost") || reference.host.starts_with("127.0.0.1");
    format!("{}://{}/v2/{}", if local { "http" } else { "https" }, reference.host, reference.repository)
}

/// The digest the tag points to right now. A `HEAD` does not count against pull limits.
pub async fn digest(http: &reqwest::Client, reference: &Reference) -> Result<String> {
    let url = format!("{}/manifests/{}", base(reference), reference.tag);
    let response = send(http, reqwest::Method::HEAD, &url, reference).await?;
    if !response.status().is_success() {
        bail!("registry answered {}", response.status());
    }
    let digest = response.headers().get("docker-content-digest").and_then(|v| v.to_str().ok());
    Ok(digest.context("registry gave no digest")?.to_string())
}

async fn head_digest(http: &reqwest::Client, reference: &Reference, tag: &str) -> Result<Option<String>> {
    let url = format!("{}/manifests/{tag}", base(reference));
    let response = send(http, reqwest::Method::HEAD, &url, reference).await?;
    if !response.status().is_success() {
        return Ok(None);
    }
    let digest = response.headers().get("docker-content-digest").and_then(|v| v.to_str().ok());
    Ok(digest.map(String::from))
}

/// Numeric tags that could name the build behind `current`, most specific first. A major-only
/// tag (`2`, `18-alpine`) only considers the same major and suffix; `latest` accepts any
/// full numeric version.
fn version_candidates(current: &str, tags: &[String]) -> Vec<String> {
    let mine = Version::parse(current);
    let mut found: Vec<(Version, String)> = tags
        .iter()
        .filter_map(|tag| Some((Version::parse(tag)?, tag.clone())))
        .filter(|(v, _)| {
            if v.numbers.len() < 2 {
                return false;
            }
            match &mine {
                Some(mine) => {
                    v.v_prefix == mine.v_prefix
                        && v.suffix == mine.suffix
                        && v.numbers[0] == mine.numbers[0]
                        && v.numbers.len() >= mine.numbers.len()
                }
                None => v.suffix.is_empty(),
            }
        })
        .collect();
    found.sort_by(|a, b| {
        b.0.numbers.cmp(&a.0.numbers).then_with(|| a.0.v_prefix.cmp(&b.0.v_prefix)).then_with(|| a.1.cmp(&b.1))
    });
    found.into_iter().map(|(_, tag)| tag).collect()
}

/// The most specific version tag pointing at `digest`, for images that publish no OCI version
/// label and only a major tag such as `:2` (uptime-kuma, postgres…).
pub async fn version_for_digest(
    http: &reqwest::Client,
    reference: &Reference,
    digest: &str,
) -> Result<Option<String>> {
    let candidates = version_candidates(&reference.tag, &tags(http, reference).await?);
    // shortcut: 80 tags, newest first; an image hundreds of versions behind may stay unversioned.
    const MAX_TAGS: usize = 80;
    const BATCH: usize = 8;
    for chunk in candidates[..candidates.len().min(MAX_TAGS)].chunks(BATCH) {
        let results = futures_util::future::join_all(chunk.iter().map(|tag| head_digest(http, reference, tag))).await;
        for (tag, result) in chunk.iter().zip(results) {
            if result?.as_deref() == Some(digest) {
                return Ok(Some(tag.clone()));
            }
        }
    }
    Ok(None)
}

pub async fn tags(http: &reqwest::Client, reference: &Reference) -> Result<Vec<String>> {
    let mut url = format!("{}/tags/list?n=1000", base(reference));
    let mut all = Vec::new();
    // shortcut: 30 pages; a repository with more tags than that reports the newest it saw.
    for _ in 0..30 {
        let response = send(http, reqwest::Method::GET, &url, reference).await?;
        if !response.status().is_success() {
            bail!("registry answered {}", response.status());
        }
        let next = response
            .headers()
            .get(LINK)
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.contains("rel=\"next\""))
            .and_then(|v| v.split(['<', '>']).nth(1))
            .map(String::from);
        let body: Value = response.json().await?;
        all.extend(body["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)));
        match next {
            Some(path) if path.starts_with("http") => url = path,
            Some(path) => {
                let parsed = reqwest::Url::parse(&url)?;
                url = parsed.join(&path)?.to_string();
            }
            None => break,
        }
    }
    Ok(all)
}

/// A newer tag of the same shape as `current`: the highest one within the same major version,
/// else the highest of all. `1.2.3-alpine` never proposes `1.3.0` or a `-bookworm` build.
pub fn newer_tag(current: &str, tags: &[String]) -> Option<String> {
    let mine = Version::parse(current).filter(|v| v.numbers.len() >= 2)?;
    let newer: Vec<(Version, &String)> = tags
        .iter()
        .filter_map(|t| Some((Version::parse(t)?, t)))
        .filter(|(v, _)| v.same_shape(&mine) && v.numbers > mine.numbers)
        .collect();
    let highest = |same_major: bool| {
        newer
            .iter()
            .filter(|(v, _)| !same_major || v.numbers[0] == mine.numbers[0])
            .max_by(|a, b| a.0.numbers.cmp(&b.0.numbers))
            .map(|(_, t)| (*t).clone())
    };
    highest(true).or_else(|| highest(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references() {
        let r = parse("nginx").unwrap();
        assert_eq!((r.host.as_str(), r.repository.as_str(), r.tag.as_str()), ("registry-1.docker.io", "library/nginx", "latest"));
        let r = parse("localhost:5000/a/b:1.2").unwrap();
        assert_eq!((r.host.as_str(), r.repository.as_str(), r.tag.as_str()), ("localhost:5000", "a/b", "1.2"));
        assert_eq!(parse("docker.io/o/r:v1").unwrap().repository, "o/r");
        assert!(parse("o/r@sha256:abc").is_none());
    }

    #[test]
    fn a_major_only_tag_looks_for_full_versions_of_that_major() {
        let tags: Vec<String> = ["2", "2.5.14", "2.5.13", "2.5.14-beta", "3.0.0", "v2.5.14", "latest", "1.10.0"]
            .map(String::from)
            .to_vec();
        assert_eq!(version_candidates("2", &tags), ["2.5.14", "2.5.13"]);
        let alpine: Vec<String> = ["18.7-alpine", "18.8-alpine", "19.0-alpine", "18.7"]
            .map(String::from)
            .to_vec();
        assert_eq!(version_candidates("18-alpine", &alpine), ["18.8-alpine", "18.7-alpine"]);
        assert_eq!(version_candidates("v2", &tags), ["v2.5.14"]);
        assert_eq!(version_candidates("latest", &tags).first().map(String::as_str), Some("3.0.0"));
    }

    #[test]
    fn only_a_newer_tag_of_the_same_shape_is_proposed() {
        let tags: Vec<String> = ["1.2.3", "1.3.0", "1.10.0", "2.0.0-rc1", "2.0", "1.4.0-alpine", "latest", "v9.0.0"]
            .map(String::from)
            .to_vec();
        assert_eq!(newer_tag("1.2.3", &tags).as_deref(), Some("1.10.0"));
        let database: Vec<String> = ["18.7-alpine", "18.8-alpine", "19.0-alpine"].map(String::from).to_vec();
        assert_eq!(newer_tag("18.7-alpine", &database).as_deref(), Some("18.8-alpine"));
        assert_eq!(newer_tag("18.8-alpine", &database).as_deref(), Some("19.0-alpine"));
        assert_eq!(newer_tag("1.2.3-alpine", &tags).as_deref(), Some("1.4.0-alpine"));
        assert_eq!(newer_tag("1.10.0", &tags), None);
        assert_eq!(newer_tag("latest", &tags), None);
        assert_eq!(newer_tag("18", &tags), None);
    }
}
