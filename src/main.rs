//! Dozy: watches container updates, summarizes them, applies the safe ones and gives a verdict.

mod app;
mod brain;
mod commands;
mod config;
mod docker;
mod enrich;
mod i18n;
mod notes;
mod notify;
mod observe;
mod policy;
mod push;
mod registry;
mod sources;
mod store;
mod tasks;
mod update;
mod version;
mod web;

pub use app::{App, now};

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;
use update::Mode;

#[derive(Parser)]
#[command(version, about = "Watches container updates, summarizes them and gives a verdict.")]
struct Cli {
    /// Path of dozy.toml; brain.toml is read from the same directory.
    #[arg(long, env = "DOZY_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Observe, summarize, notify and serve the web page.
    Serve,
    /// Run one observation and summary cycle.
    Check,
    /// Fetch new images and apply what may be applied.
    Update {
        /// Only this `project/service`.
        service: Option<String>,
        /// Record what is available, apply nothing.
        #[arg(long)]
        check: bool,
        /// Record and apply nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Show the release notes Dozy would read between two versions.
    Notes { repository: String, from: String, to: String },
    /// Apply an update that is waiting.
    Apply { id: i64 },
    /// Keep a waiting update aside.
    Hold { id: i64 },
    /// Propose a held update again.
    Release { id: i64 },
    /// Put the previous image back.
    Rollback { id: i64 },
    /// Print what is being watched.
    Status,
    /// Send booby-trapped sample notes to the summarizer and show what comes back.
    TestBrain,
    /// Show the daily message; --send publishes it.
    Digest {
        #[arg(long)]
        send: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let app = app::load(cli.config)?;
    match cli.command {
        Command::Serve => tasks::serve(Arc::new(app)).await?,
        Command::Check => {
            observe::tick(&app, now()).await?;
            enrich::enrich_pending(&app).await?;
        }
        Command::Update { service, check, dry_run } => {
            let mode = if dry_run { Mode::DryRun } else if check { Mode::Check } else { Mode::Apply };
            for line in update::run(&app, mode, service.as_deref()).await? {
                println!("{line}");
            }
        }
        Command::Notes { repository, from, to } => commands::release_notes(&app, repository, from, to).await?,
        Command::Apply { id } => update::apply(&app, id).await?,
        Command::Hold { id } => update::set_held(&app, id, true)?,
        Command::Release { id } => update::set_held(&app, id, false)?,
        Command::Rollback { id } => update::rollback(&app, id, "asked by the owner").await?,
        Command::Status => commands::status(&app)?,
        Command::TestBrain => commands::test_brain(&app).await?,
        Command::Digest { send } => commands::digest(&app, send).await?,
    }
    Ok(())
}
