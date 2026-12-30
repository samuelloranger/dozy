//! The command-line commands that print something.

use crate::config::Backend;
use crate::i18n::{fill, s};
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
            let token = app.config().github.token.read()?;
            let configured = format!("github:{repository}");
            match notes::fetch(&app.http, token.as_deref(), Some(&configured), &update).await? {
                Some(n) => println!("{} {}\n\n{}", n.kind, n.url, n.text),
                None => println!("{}", s().cli_no_notes),
            }
    Ok(())
}

pub fn status(app: &App) -> Result<()> {
            let watching = app.store.watching()?;
            println!("{}", fill(s().cli_status, &[("services", app.store.known()?.len().to_string()), ("watching", watching.len().to_string())]));
            for u in app.store.since(now() - 7 * 86400)? {
                let verdict = u.verify_verdict.as_deref().map_or(String::new(), |v| format!("  verification: {v}"));
                println!("{:>4}  {:<32} {:<28} {}{}", u.id, u.key, notify::version(&u), u.status, verdict);
            }
    Ok(())
}

pub async fn test_brain(app: &App) -> Result<()> {
            let request = brain::Request { service: "example", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
            let started = std::time::Instant::now();
            let a = brain::assess(&app.brain(), &app.http, &app.store, &app.config().data_dir, &app.config().language, &request)
                .await?;
            println!("{}", fill(s().cli_answered, &[("seconds", format!("{:.1}", started.elapsed().as_secs_f64()))]));
            println!("{}", fill(s().cli_risk_summary, &[("risk", a.risk.clone()), ("summary", a.summary.clone()), ("quotes", format!("{:#?}", a.breaking))]));
    Ok(())
}

pub async fn digest(app: &App, send: bool) -> Result<()> {
            let updates = app.store.since(now() - 86400)?;
            let (title, message, _) = notify::compose(&updates, app.brain().backend != Backend::None);
            println!("{title}\n{message}");
            if send {
                notify::digest(app, now()).await?;
            }
    Ok(())
}
