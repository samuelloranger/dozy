//! Recreating services: moving a tag, asking compose, then reading what really runs.

use super::project_containers;
use super::edit;
use crate::docker::{self, Container, Project};
use crate::store::Update;
use crate::{App, now};
use anyhow::Result;
use std::collections::BTreeMap;

pub(super) fn hold_name(key: &str) -> String {
    let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    format!("dozy-hold-{safe}")
}

pub async fn release_hold(key: &str) {
    docker::release(&hold_name(key)).await;
}

/// Containers that live in another container's network must be recreated with it.
pub(super) fn with_dependents<'a>(containers: &'a BTreeMap<String, Container>, owner: &'a Container) -> Vec<&'a str> {
    let shared = format!("container:{}", owner.id);
    let mut services = vec![owner.service.as_str()];
    services.extend(
        containers
            .values()
            .filter(|c| c.project == owner.project && c.network_mode == shared)
            .map(|c| c.service.as_str()),
    );
    services
}

/// Puts the update's image under its reference, edits the compose tag for a manual bump, and
/// recreates the services. Never pulls, never touches dependencies.
pub(super) async fn switch_update(project: &Project, u: &Update, target: bool, services: &[&str]) -> Result<()> {
    let service = u.key.split_once('/').map_or(u.key.as_str(), |(_, service)| service);
    let (image, reference) = if target {
        (&u.to_image, u.to_ref.as_deref().unwrap_or(&u.image_ref))
    } else {
        (&u.from_image, u.image_ref.as_str())
    };
    if let Some(new_ref) = &u.to_ref {
        if target {
            edit::point(project, service, &u.image_ref, new_ref).await?;
        } else {
            edit::point(project, service, new_ref, &u.image_ref).await?;
        }
    }
    docker::tag(image, reference).await?;
    let mut args = vec!["up", "-d", "--no-deps", "--pull", "never"];
    args.extend(services);
    project.compose(&args).await.map(drop)
}

pub(super) async fn remember(app: &App, project: &str, services: &[&str]) -> Result<BTreeMap<String, Container>> {
    let containers = project_containers(project).await?;
    for service in services {
        if let Some(c) = containers.get(&format!("{project}/{service}")) {
            app.store.save_service(c, now())?;
        }
    }
    Ok(containers)
}

/// `compose` can report an error although the service runs the new image: look before judging.
pub(super) fn landed(c: Option<&Container>, image: &str, compose_succeeded: bool) -> bool {
    c.is_some_and(|c| c.image_id == image && (compose_succeeded || matches!(c.state.as_str(), "running" | "restarting")))
}

pub(super) fn up_and_running(c: Option<&Container>, image: &str) -> bool {
    c.is_some_and(|c| c.image_id == image && matches!(c.state.as_str(), "running" | "restarting"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_dependents_follow_their_owner() {
        let c = |service: &str, id: &str, network: &str| {
            (format!("p/{service}"), Container {
                project: "p".into(), service: service.into(), id: id.into(), network_mode: network.into(),
                ..Default::default()
            })
        };
        let all = BTreeMap::from([c("vpn", "v1", "bridge"), c("client", "c1", "container:v1"), c("other", "o1", "bridge")]);
        assert_eq!(with_dependents(&all, &all["p/vpn"]), ["vpn", "client"]);
        assert_eq!(with_dependents(&all, &all["p/client"]), ["client"]);
    }

    #[test]
    fn a_compose_error_is_judged_on_what_runs() {
        let c = |image: &str, state: &str| Container { image_id: image.into(), state: state.into(), ..Default::default() };
        assert!(landed(Some(&c("new", "running")), "new", false));
        assert!(!landed(Some(&c("new", "created")), "new", false));
        assert!(landed(Some(&c("new", "exited")), "new", true));
        assert!(!landed(Some(&c("old", "running")), "new", true));
        assert!(!landed(None, "new", true));
    }
}
