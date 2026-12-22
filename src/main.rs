mod brain;
mod config;
mod docker;
mod manage;
mod notes;
mod notify;
mod observer;
mod policy;
mod registry;
mod store;
mod updater;
mod version;
mod web;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use config::{Backend, Brain, Config};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use updater::Mode;
use std::time::Duration;
use store::{Store, Update};

pub struct App {
    pub config: Config,
    pub brain: Brain,
    pub store: Store,
    pub http: reqwest::Client,
    /// Where dozy.toml is, so that the settings page can write next to it.
    pub config_path: PathBuf,
    /// One look for new images at a time.
    pub running: tokio::sync::Mutex<()>,
    /// Set when the process is asked to stop: nothing new starts.
    pub stopping: AtomicBool,
    /// Signalled by the settings page: stop cleanly and let the service manager start again.
    pub reload: tokio::sync::Notify,
}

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

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn load(path: Option<PathBuf>) -> Result<App> {
    let path = match path {
        Some(path) => path,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".config/dozy/dozy.toml"),
    };
    let config = Config::load(&path)?;
    let brain = Brain::load(&path.with_file_name("brain.toml"))?;
    let store = Store::open(&config.data_dir.join("dozy.db"))?;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(3)).build()?;
    Ok(App {
        config,
        brain,
        store,
        http,
        config_path: path,
        running: Default::default(),
        stopping: AtomicBool::new(false),
        reload: Default::default(),
    })
}

/// Notes and summary of one update. Saved at each step; failures are retried later.
pub async fn enrich_one(app: &App, u: &mut Update) -> Result<()> {
    let token = app.config.github.token.read().unwrap_or_else(|e| {
        eprintln!("GitHub token: {e:#}");
        None
    });
    let configured = app.config.services.get(&u.key).and_then(|s| s.notes.clone());
    u.attempts += 1;
    let found = match notes::fetch(&app.http, token.as_deref(), configured.as_deref(), u).await {
        Ok(found) => found,
        Err(e) => {
            u.brain_error = Some(format!("notes: {e:#}"));
            return app.store.save_enrichment(u, u.attempts >= 3);
        }
    };
    let Some(found) = found else {
        u.notes_kind = Some("none".into());
        u.brain_error = None;
        return app.store.save_enrichment(u, true);
    };
    u.notes_kind = Some(found.kind.into());
    u.notes_url = Some(found.url);
    u.brain_error = None;
    if app.brain.backend == Backend::None {
        return app.store.save_enrichment(u, true);
    }
    let request = brain::Request {
        service: notify::name(&u.key),
        from: u.from_version.as_deref().unwrap_or("?"),
        to: u.to_version.as_deref().unwrap_or("?"),
        notes: &found.text,
    };
    let language = &app.config.language;
    match brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, language, &request).await {
        Ok(a) => {
            u.summary = Some(a.summary);
            u.risk = Some(a.risk);
            u.breaking = a.breaking;
            app.store.save_enrichment(u, true)
        }
        Err(e) => {
            eprintln!("summarizer: {e:#}");
            u.brain_error = Some(format!("{e:#}"));
            app.store.save_enrichment(u, u.attempts >= 3)
        }
    }
}

async fn enrich(app: &App) -> Result<()> {
    for mut u in app.store.to_enrich(5)? {
        enrich_one(app, &mut u).await?;
    }
    Ok(())
}

/// True once per day, after `at`. The very first run after that time waits for tomorrow.
fn due(app: &App, at: &str, marker: &str) -> Result<bool> {
    let local = chrono::Local::now();
    let at = chrono::NaiveTime::parse_from_str(at, "%H:%M")?;
    let today = local.date_naive().to_string();
    let done = app.store.meta(marker)?;
    if done.is_none() && local.time() >= at {
        app.store.set_meta(marker, &today)?;
        return Ok(false);
    }
    Ok(local.time() >= at && done.as_deref() != Some(today.as_str()))
}

fn today() -> String {
    chrono::Local::now().date_naive().to_string()
}

/// Runs the daily update beside the observer, which keeps watching meanwhile.
async fn update_daily(app: Arc<App>) {
    let Some(at) = app.config.update_at.clone() else { return };
    while !app.stopping.load(Ordering::SeqCst) {
        match due(&app, &at, "update_day") {
            Ok(true) => {
                // Marked first: a crash in the middle must not replay the run in a loop.
                if let Err(e) = app.store.set_meta("update_day", &today()) {
                    eprintln!("update: {e:#}");
                } else {
                    match updater::run(&app, Mode::Apply, None).await {
                        Ok(report) => report.iter().for_each(|line| eprintln!("update: {line}")),
                        Err(e) => eprintln!("update run failed: {e:#}"),
                    }
                }
            }
            Ok(false) => {}
            Err(e) => eprintln!("update: {e:#}"),
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Sends the daily message once its time has passed.
async fn daily(app: &App) -> Result<()> {
    if app.config.ntfy.is_none() {
        return Ok(());
    }
    if due(app, &app.config.digest_at, "digest_day")? {
        notify::digest(app, now()).await?;
        app.store.set_meta("digest_day", &today())?;
    }
    Ok(())
}

async fn observe(app: Arc<App>) -> Result<()> {
    let interval = config::duration(&app.config.interval)?;
    loop {
        match observer::tick(&app, now()).await {
            Ok(()) => {
                if let Some(url) = &app.config.heartbeat_url
                    && let Err(e) = app.http.get(url).timeout(Duration::from_secs(10)).send().await
                {
                    eprintln!("heartbeat: {e}");
                }
            }
            Err(e) => eprintln!("cycle failed: {e:#}"),
        }
        if let Err(e) = daily(&app).await {
            eprintln!("digest: {e:#}");
        }
        tokio::time::sleep(interval).await;
    }
}

async fn serve(app: Arc<App>) -> Result<()> {
    let observer = tokio::spawn(observe(app.clone()));
    let summaries = app.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = enrich(&summaries).await {
                eprintln!("summaries: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    });
    tokio::spawn(update_daily(app.clone()));
    let web = tokio::spawn(web::serve(app.clone()));
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r = observer => r??,
        r = web => r??,
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = app.reload.notified() => {}
    }
    // Nothing new starts; whatever is recreating a service gets to finish.
    app.stopping.store(true, Ordering::SeqCst);
    eprintln!("stopping: waiting for any change in progress");
    let _finished = updater::lock(&app.config.data_dir).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let app = load(cli.config)?;
    match cli.command {
        Command::Serve => serve(Arc::new(app)).await?,
        Command::Check => {
            observer::tick(&app, now()).await?;
            enrich(&app).await?;
        }
        Command::Update { service, check, dry_run } => {
            let mode = if dry_run { Mode::DryRun } else if check { Mode::Check } else { Mode::Apply };
            for line in updater::run(&app, mode, service.as_deref()).await? {
                println!("{line}");
            }
        }
        Command::Notes { repository, from, to } => {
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
        }
        Command::Apply { id } => updater::apply(&app, id).await?,
        Command::Hold { id } => updater::set_held(&app, id, true)?,
        Command::Release { id } => updater::set_held(&app, id, false)?,
        Command::Rollback { id } => updater::rollback(&app, id, "asked by the owner").await?,
        Command::Status => {
            let watching = app.store.watching()?;
            println!("{} services, {} under watch", app.store.known()?.len(), watching.len());
            for u in app.store.since(now() - 7 * 86400)? {
                println!("{:>4}  {:<32} {:<28} {}", u.id, u.key, notify::version(&u), u.status);
            }
        }
        Command::TestBrain => {
            let request = brain::Request { service: "example", from: "1.0.0", to: "2.0.0", notes: brain::TEST_NOTES };
            let started = std::time::Instant::now();
            let a = brain::assess(&app.brain, &app.http, &app.store, &app.config.data_dir, &app.config.language, &request)
                .await?;
            println!("answered in {:.1} s", started.elapsed().as_secs_f64());
            println!("risk: {}\nsummary: {}\nquotes: {:#?}", a.risk, a.summary, a.breaking);
        }
        Command::Digest { send } => {
            let updates = app.store.since(now() - 86400)?;
            let (title, message, _) = notify::compose(&updates, app.brain.backend != Backend::None);
            println!("{title}\n{message}");
            if send {
                notify::digest(&app, now()).await?;
            }
        }
    }
    Ok(())
}
