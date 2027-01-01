//! The long-running service: the observer, the summaries, the daily update and the daily message.

use crate::update::{self, Mode};
use crate::{App, config, enrich, notify, now, observe, self_update, sources, web};
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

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
    while !app.stopping.load(Ordering::SeqCst) {
        let at = app.config().update_at.clone();
        match at.map_or(Ok(false), |at| due(&app, &at, "update_day")) {
            Ok(true) => {
                // Marked first: a crash in the middle must not replay the run in a loop.
                if let Err(e) = app.store.set_meta("update_day", &today()) {
                    eprintln!("update: {e:#}");
                } else {
                    match update::run(&app, Mode::Apply, None).await {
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
    if app.config().ntfy.is_none() && app.store.push_subscription_count()? == 0 {
        return Ok(());
    }
    if due(app, &app.config().digest_at, "digest_day")? {
        notify::digest(app, now()).await?;
        app.store.set_meta("digest_day", &today())?;
    }
    Ok(())
}

async fn observer(app: Arc<App>) -> Result<()> {
    loop {
        match observe::tick(&app, now()).await {
            Ok(()) => {
                if let Some(url) = &app.config().heartbeat_url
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
        // Outside the observer lock: a slow notification channel must not
        // hold back an apply. Once per pin, inside its last week.
        update::remind_expiring_pins(&app).await;
        let interval = config::duration(&app.config().interval)?;
        tokio::select! {
            _ = tokio::time::sleep(interval) => {}
            _ = app.changed.notified() => {}
        }
    }
}


/// The daily self-update check, when opted in: it records and notifies, never installs.
/// Applying is the owner's approval, in Settings or with `dozy self-update`.
async fn self_update_daily(app: Arc<App>) {
    while !app.stopping.load(Ordering::SeqCst) {
        let config = app.config();
        let due_now = if config.self_update_check { due(&app, &config.digest_at, "self_update_day") } else { Ok(false) };
        match due_now {
            Ok(true) => {
                let _ = app.store.set_meta("self_update_day", &today());
                let token = app.config().github.token.read().ok().flatten();
                match self_update::check(&app.http, token.as_deref()).await {
                    Ok(Some(available)) => {
                        let _ = app.store.set_meta("self_update_available", &available.tag);
                        let _ = app.store.set_meta("self_update_checked_at", &now().to_string());
                        if app.store.meta("self_update_notified").ok().flatten().as_deref() != Some(&available.tag)
                            && notify::self_update_available(&app, &available.tag).await.is_ok()
                        {
                            let _ = app.store.set_meta("self_update_notified", &available.tag);
                        }
                    }
                    Ok(None) => {
                        let _ = app.store.set_meta("self_update_available", "");
                        let _ = app.store.set_meta("self_update_checked_at", &now().to_string());
                    }
                    Err(e) => eprintln!("self-update check: {e:#}"),
                }
            }
            Ok(false) => {}
            Err(e) => eprintln!("self-update check: {e:#}"),
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

pub async fn serve(app: Arc<App>) -> Result<()> {
    let observer = tokio::spawn(observer(app.clone()));
    let summaries = app.clone();
    tokio::spawn(async move {
        loop {
            // First: a summary needs to know whether its service's label can be trusted.
            if let Err(e) = sources::revalidate(&summaries, None, false).await {
                eprintln!("sources: {e:#}");
            }
            if let Err(e) = enrich::enrich_pending(&summaries).await {
                eprintln!("summaries: {e:#}");
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(300)) => {}
                _ = summaries.enrich_again.notified() => {}
            }
        }
    });
    tokio::spawn(update_daily(app.clone()));
    // The planner's maintenance window (#18): an approved batch runs when
    // its window arrives, revalidated step by step.
    let planner = app.clone();
    tokio::spawn(async move {
        while !planner.stopping.load(Ordering::SeqCst) {
            if let Err(e) = update::planner::run_due(&planner).await {
                eprintln!("planner: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
    tokio::spawn(self_update_daily(app.clone()));
    let web = tokio::spawn(web::serve(app.clone()));
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r = observer => r??,
        r = web => r??,
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = app.restart.notified() => {}
    }
    // Nothing new starts; whatever is recreating a service gets to finish.
    app.stopping.store(true, Ordering::SeqCst);
    eprintln!("stopping: waiting for any change in progress");
    let _finished = update::lock(&app.config().data_dir).await?;
    Ok(())
}
