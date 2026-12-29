//! Where each service's notes can be read. Looked at again every day and on every check, so a gap
//! closes by itself once a project starts publishing releases.

use crate::docker::{self, Container, Project};
use crate::store::Source;
use crate::{App, notes, now, registry};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

const AGAIN_AFTER: i64 = 86400;

/// Verifies the services that are new, changed image or were last looked at a day ago.
/// `force` looks at all of them again, or only at `only`.
pub async fn revalidate(app: &App, only: Option<&str>, force: bool) -> Result<()> {
    let token = app.config().github.token.read().unwrap_or_else(|e| {
        eprintln!("GitHub token: {e:#}");
        None
    });
    let mut built: HashMap<String, HashSet<String>> = HashMap::new();
    for c in docker::containers(&app.config().stacks_dir).await? {
        if app.stopping.load(Ordering::SeqCst) {
            break;
        }
        let key = c.key();
        let fresh = |s: &Source| s.image_id == c.image_id && now() - s.checked_at < AGAIN_AFTER;
        if only.is_some_and(|k| k != key) || (!force && app.store.source(&key)?.is_some_and(|s| fresh(&s))) {
            continue;
        }
        if !built.contains_key(&c.project) {
            match Project::from(&c).built_services().await {
                Ok(services) => {
                    built.insert(c.project.clone(), services);
                }
                Err(e) => {
                    eprintln!("sources {key}: {e:#}");
                    continue;
                }
            }
        }
        match verify(app, &c, built[&c.project].contains(&c.service), token.as_deref()).await {
            Ok((kind, repo)) => {
                let source = Source { image_id: c.image_id.clone(), kind: kind.into(), repo, checked_at: now() };
                app.store.save_source(&key, &source)?;
            }
            // GitHub unreachable or out of quota: keep what was known, try again next round.
            Err(e) => eprintln!("sources {key}: {e:#}"),
        }
    }
    Ok(())
}

/// An image built here carries its base image's label, unless the label names the image itself.
fn inherited(label: Option<&str>, image_ref: &str) -> bool {
    let own = registry::parse(image_ref).map(|r| r.repository);
    !matches!((label, own), (Some(label), Some(own)) if label.eq_ignore_ascii_case(&own))
}

async fn verify(app: &App, c: &Container, built: bool, token: Option<&str>) -> Result<(&'static str, Option<String>)> {
    let label = c.source.as_deref().and_then(notes::repo_slug);
    if built && inherited(label.as_deref(), &c.image_ref) {
        return Ok(("local", None));
    }
    if label.is_some() {
        return Ok(("label", label));
    }
    if c.image_ref.contains('@') || c.image_ref.starts_with("sha256:") {
        return Ok(("pinned", None));
    }
    let tag = registry::parse(&c.image_ref).map(|r| r.tag);
    let versions: Vec<&str> = [c.version.as_deref(), tag.as_deref()].into_iter().flatten().collect();
    let repo = notes::discover(&app.http, token, &c.image_ref, &versions).await?;
    Ok((if repo.is_some() { "found" } else { "none" }, repo))
}

#[cfg(test)]
mod tests {
    use super::inherited;

    #[test]
    fn a_base_image_label_is_not_the_project() {
        assert!(inherited(Some("oven-sh/bun"), "app:local"));
        assert!(inherited(None, "app:latest"));
        assert!(!inherited(Some("owner/app"), "ghcr.io/owner/app:latest"));
    }
}
