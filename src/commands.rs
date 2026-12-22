//! The command-line commands that print something.

use crate::config::Backend;
use crate::store::Update;
use crate::{App, brain, notes, notify, now};
use anyhow::Result;

/// The release notes Dozy would read between two versions.
pub async fn release_notes(app: &App, repository: String, from: String, to: String) -> Result<()> {
            let update = Update {
                from_version: Some(from),
                to_version: Some(to),
                ..Default::default()
            };
            let token = app.config.github.token.read()?;
            let configured = format!("github:{repository}");
            match notes::fetch(&app.http, token.as_deref(), Some(&configured), &update).await? {
                Some(n) => println!("{} {}\n\n{}", n.kind, n.url, n.text),
                None => println!("no notes found"),
            }
    Ok(())
}

pub fn status(app: &App) -> Result<()> {
            let watching = app.store.watching()?;
            println!("{} services, {} under watch", app.store.known()?.len(), watching.len());
            for u in app.store.since(now() - 7 * 86400)? {
                println!("{:>4}  {:<32} {:<28} {}", u.id, u.key, notify::version(&u), u.status);
            }
    Ok(())
}

pub async fn test_brain(app: &App) -> Result<()> {
            let request = brain::Request { service: "example", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
            let started = std::time::Instant::now();
            let a = brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, &app.config.language, &request)
                .await?;
            println!("answered in {:.1} s", started.elapsed().as_secs_f64());
            println!("risk: {}\nsummary: {}\nquotes: {:#?}", a.risk, a.summary, a.breaking);
    Ok(())
}

pub async fn digest(app: &App, send: bool) -> Result<()> {
            let updates = app.store.since(now() - 86400)?;
            let (title, message, _) = notify::compose(&updates, app.brain.backend != Backend::None);
            println!("{title}\n{message}");
            if send {
                notify::digest(app, now()).await?;
            }
    Ok(())
}
