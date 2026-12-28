//! Manually moving a written image tag: pull the new tag, edit the compose file when applied,
//! keep the usual backup, watch and rollback path.

use super::edit;
use super::rules::{backup_fresh, lane, stateful};
use super::{apply, back_up_and_apply, stopping};
use crate::docker::{self, Image, Project};
use crate::policy::Lane;
use crate::store::Update;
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
pub async fn bump(app: &Arc<App>, project: &str, service: &str, requested_tag: Option<&str>) -> Result<i64> {
    if stopping(app) {
        bail!("Dozy redémarre, réessaie dans un instant");
    }
    let key = format!("{project}/{service}");
    let _one = app.bumping.lock().await;
    let found = docker::containers(&app.config.stacks_dir).await?;
    let c = found.into_iter().find(|c| c.key() == key).ok_or_else(|| anyhow!("Service introuvable dans Docker."))?;
    if app.config.services.get(&key).is_some_and(|s| s.ignore) {
        bail!("Service ignoré par la configuration.");
    }
    if lane(app, &c) == Lane::Never {
        bail!("Service exclu des mises à jour.");
    }
    let reference = registry::parse(&c.image_ref).ok_or_else(|| anyhow!("L’image actuelle n’a pas de tag à changer."))?;
    let tag = match requested_tag.map(str::trim).filter(|tag| !tag.is_empty()) {
        Some(tag) => tag.to_string(),
        None => app
            .store
            .new_tags(false)?
            .into_iter()
            .find(|t| t.key == key)
            .map(|t| t.latest)
            .ok_or_else(|| anyhow!("Aucune nouvelle version connue pour {key}."))?,
    };
    if !valid_tag(&tag) {
        bail!("Tag invalide : {tag}");
    }
    if tag == reference.tag {
        bail!("Le service utilise déjà le tag {tag}.");
    }
    let new_ref = format!("{}:{tag}", reference.name);
    let project = Project::from(&c);
    let declared = project.declared_images().await.context("lecture de la configuration compose")?;
    match declared.get(service) {
        Some(image) if image == &c.image_ref => {}
        Some(image) => bail!("Le fichier compose déclare {image} au lieu de {}.", c.image_ref),
        None => bail!("Service sans image déclarée dans le fichier compose."),
    }
    edit::check_editable(&project, service, &c.image_ref)?;

    docker::pull(&new_ref).await.with_context(|| format!("Téléchargement de {new_ref} impossible"))?;
    let new = docker::image(&new_ref).await?;
    let old = docker::image(&c.image_id).await.context("image actuelle")?;
    let record = update_record(&c, &old, &new, &new_ref, now());
    let id = app.store.add_bump(&record, record.detected_at)?;
    drop(_one);

    if stateful(app, &key) && !backup_fresh(app, &key) {
        back_up_and_apply(app.clone(), id);
    } else {
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = apply(&app, id).await {
                eprintln!("bump {id}: {e:#}");
            }
        });
    }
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
