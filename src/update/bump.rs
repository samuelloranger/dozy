//! Manually moving a written image tag: pull the new tag, edit the compose file when applied,
//! keep the usual backup, watch and rollback path.

use super::edit;
use super::rules::{backup_fresh, lane, stateful};
use super::{apply, back_up_and_apply, journal, stopping};
use crate::docker::{self, Image, Project};
use crate::i18n::{fill, s};
use crate::policy::Lane;
use crate::store::{Actor, NewDecision, Update, action};
use crate::{App, now, registry};
use anyhow::{Context, Result, anyhow, bail};
use std::sync::Arc;

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 128
        && tag.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Starts a manual tag bump and returns the update's id. The pull happens before anything is
/// recorded or changed, so a bad tag or an unreachable registry changes nothing.
pub async fn bump(app: &Arc<App>, project: &str, service: &str, requested_tag: Option<&str>, actor: Actor) -> Result<i64> {
    if stopping(app) {
        bail!("{}", s().reason_shutting_down);
    }
    let key = format!("{project}/{service}");
    let _one = app.bumping.lock().await;
    let found = docker::containers(&app.config().stacks_dir).await?;
    let c = found.into_iter().find(|c| c.key() == key).ok_or_else(|| anyhow!("{}", s().err_service_not_in_docker))?;
    if app.config().services.get(&key).is_some_and(|s| s.ignore) {
        bail!("{}", s().err_service_ignored);
    }
    if lane(app, &c) == Lane::Never {
        bail!("{}", s().reason_excluded);
    }
    if let Some(pin) = super::pinned(app, &key)? {
        bail!("{}", fill(s().err_service_pinned, &[("key", key.clone()), ("date", super::date_of(pin.until))]));
    }
    let reference = registry::parse(&c.image_ref).ok_or_else(|| anyhow!("{}", s().err_no_tag_to_change))?;
    let tag = match requested_tag.map(str::trim).filter(|tag| !tag.is_empty()) {
        Some(tag) => tag.to_string(),
        None => app
            .store
            .new_tags(false)?
            .into_iter()
            .find(|t| t.key == key)
            .map(|t| t.latest)
            .ok_or_else(|| anyhow!("{}", fill(s().err_no_newer_known, &[("key", key.clone())])))?,
    };
    if !valid_tag(&tag) {
        bail!("{}", fill(s().err_invalid_tag, &[("tag", tag.clone())]));
    }
    if tag == reference.tag {
        bail!("{}", fill(s().err_already_tag, &[("tag", tag.clone())]));
    }
    let new_ref = format!("{}:{tag}", reference.name);
    let project = Project::from(&c);
    let declared = project.declared_images().await.context(s().err_read_compose_config)?;
    match declared.get(service) {
        Some(image) if image == &c.image_ref => {}
        Some(image) => bail!("{}", fill(s().err_compose_declares, &[("declared", image.clone()), ("expected", c.image_ref.clone())])),
        None => bail!("{}", s().err_no_declared_image),
    }
    edit::check_editable(&project, service, &c.image_ref)?;

    docker::pull(&new_ref).await.with_context(|| fill(s().err_pull_failed, &[("image", new_ref.clone())]))?;
    let new = docker::image(&new_ref).await?;
    let old = docker::image(&c.image_id).await.context(s().err_current_image)?;
    let record = update_record(&c, &old, &new, &new_ref, now());
    let id = app.store.add_bump(&record, record.detected_at)?;
    journal(app, NewDecision::new(action::BUMP, actor.clone()).update(id, &key).reason(format!("tag {tag}")));
    drop(_one);

    let mut read = Update { id, ..record };
    let app = app.clone();
    tokio::spawn(async move {
        // Read first: what the apply journals as crossed is then what there was to know.
        if let Err(e) = crate::enrich::enrich_one(&app, &mut read).await {
            eprintln!("notes of bump {id}: {e:#}");
        }
        if stateful(&app, &key) && !backup_fresh(&app, &key) {
            back_up_and_apply(app, id, actor);
        } else if let Err(e) = apply(&app, id, actor).await {
            eprintln!("bump {id}: {e:#}");
        }
    });
    Ok(id)
}

fn update_record(c: &docker::Container, old: &Image, new: &Image, new_ref: &str, at: i64) -> Update {
    Update {
        key: c.key(),
        image_ref: c.image_ref.clone(),
        to_ref: Some(new_ref.to_string()),
        from_image: c.image_id.clone(),
        to_image: new.id.clone(),
        from_version: old.version.clone(),
        to_version: new.version.clone(),
        from_revision: old.revision.clone(),
        to_revision: new.revision.clone(),
        source: new.source.clone(),
        target_digest: new.digests.first().cloned().or_else(|| Some(new_ref.to_string())),
        detected_at: at,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::valid_tag;

    #[test]
    fn tags_follow_docker_syntax() {
        for good in ["2.1.1", "v1.2.3", "1.0.0-alpine", "sha-abc_1"] {
            assert!(valid_tag(good), "{good}");
        }
        for bad in ["", "latest tag", "a/b", "a:b", "a@sha256:abc", ".hidden", "-x", "é"] {
            assert!(!valid_tag(bad), "{bad}");
        }
    }
}
