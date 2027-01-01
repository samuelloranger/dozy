//! Dozy: watches container updates, summarizes them, applies the safe ones and gives a verdict.

mod app;
mod brain;
mod commands;
mod config;
mod docker;
mod enrich;
mod install;
mod i18n;
mod notes;
mod notify;
mod observe;
mod planner;
mod policy;
mod push;
mod registry;
mod risk;
mod self_update;
mod sources;
mod store;
mod tasks;
mod update;
mod verify;
mod version;
mod web;

pub use app::{App, now};

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;
use update::Mode;

#[derive(Parser)]
#[command(version = version::CURRENT, about = "Watches container updates, summarizes them and gives a verdict.")]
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
    /// Print the running version.
    Version,
    /// Install Dozy as a systemd user service.
    Install {
        #[command(subcommand)]
        what: ServiceWhat,
    },
    /// Remove the systemd user service Dozy installed.
    Uninstall {
        #[command(subcommand)]
        what: ServiceWhat,
    },
    /// Check for a newer Dozy release and, with your approval, install it.
    /// Without --check this is the approval: it installs, restarts the service
    /// and rolls the binary back if the new one does not answer /healthz.
    SelfUpdate {
        /// Only report whether a newer release exists; install nothing.
        #[arg(long)]
        check: bool,
    },
    /// Internal: the detached post-restart health check spawned by a page
    /// self-update (runs as dozy.prev in a transient systemd unit). Not for
    /// direct use.
    #[command(hide = true)]
    SelfUpdateVerify {
        #[arg(long)]
        listen: String,
        #[arg(long)]
        binary: PathBuf,
        #[arg(long)]
        tag: String,
        #[arg(long, default_value = "en")]
        language: String,
    },
}

#[derive(Subcommand)]
enum ServiceWhat {
    Service,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    // These must work before any configuration exists (fresh install, broken config).
    match &cli.command {
        Command::Version => {
            println!("dozy {}", version::CURRENT);
            return Ok(());
        }
        Command::Install { .. } => {
            let config = config_path_of(cli.config.as_deref());
            return install::install_service(&listen_of(&config), &config);
        }
        Command::Uninstall { .. } => return install::uninstall_service(),
        Command::SelfUpdate { check } => return self_update_cli(cli.config.as_deref(), *check).await,
        Command::SelfUpdateVerify { listen, binary, tag, language } => {
            return self_update::verify_after_restart(listen, binary, tag, language);
        }
        _ => {}
    }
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
        Command::Apply { id } => update::apply(&app, id, store::Actor::cli()).await?,
        Command::Hold { id } => update::set_held(&app, id, true, store::Actor::cli())?,
        Command::Release { id } => update::set_held(&app, id, false, store::Actor::cli())?,
        Command::Rollback { id } => update::rollback(&app, id, "asked by the owner", store::Actor::cli()).await?,
        Command::Status => commands::status(&app)?,
        Command::TestBrain => commands::test_brain(&app).await?,
        Command::Digest { send } => commands::digest(&app, send).await?,
        Command::Version
        | Command::Install { .. }
        | Command::Uninstall { .. }
        | Command::SelfUpdate { .. }
        | Command::SelfUpdateVerify { .. } => unreachable!(),
    }
    Ok(())
}

/// The resolved dozy.toml path: `--config`/`DOZY_CONFIG` when given, the
/// default otherwise, made absolute so a unit file can pin it as-is.
fn config_path_of(config: Option<&std::path::Path>) -> PathBuf {
    let path = config.map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/dozy/dozy.toml")
    });
    std::path::absolute(&path).unwrap_or(path)
}

/// The configured listen address when a config loads, the default otherwise.
fn listen_of(path: &std::path::Path) -> String {
    config::Config::load(path).map(|c| c.listen).unwrap_or_else(|_| "127.0.0.1:7430".into())
}

async fn self_update_cli(config_path: Option<&std::path::Path>, check_only: bool) -> Result<()> {
    let path = config_path_of(config_path);
    let loaded = app::load_config_only(&path).ok();
    if let Some(config) = &loaded {
        i18n::set_language(&config.language);
    }
    // Same resolution as the page: UI-rotated (encrypted) token, file,
    // env file, command, DOZY_GITHUB_TOKEN / GITHUB_TOKEN.
    // The variables still work when the configuration does not load.
    let token = loaded
        .as_ref()
        .and_then(|c| c.github.token.read().ok().flatten())
        .or_else(|| ["DOZY_GITHUB_TOKEN", "GITHUB_TOKEN"].iter().find_map(|name| std::env::var(name).ok()));
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(3)).build()?;
    if check_only {
        match self_update::check(&http, token.as_deref()).await? {
            Some(available) => println!(
                "{}",
                i18n::fill(i18n::s().self_update_available, &[("tag", available.tag), ("current", version::CURRENT.to_string())])
            ),
            None => println!(
                "{}",
                i18n::fill(i18n::s().self_update_up_to_date, &[("version", version::CURRENT.to_string())])
            ),
        }
        return Ok(());
    }
    let (listen, data_dir) = match loaded {
        Some(config) => (config.listen, Some(config.data_dir)),
        None => ("127.0.0.1:7430".into(), None),
    };
    let (outcome, installed) = self_update::apply_from_cli(&http, token.as_deref(), &listen, data_dir.as_deref()).await?;
    // Journal what was installed, when the database is reachable from here.
    if let Some(tag) = installed
        && let Some(dir) = &data_dir
        && let Ok(store) = store::Store::open(&dir.join("dozy.db"))
    {
        let entry = store::NewDecision::new(store::action::SELF_UPDATE, store::Actor::cli())
            .reason(format!("{} -> {tag}", version::CURRENT));
        if let Err(e) = store.record_decision(&entry) {
            eprintln!("decisions audit: {e:#}");
        }
    }
    println!("{outcome}");
    Ok(())
}
