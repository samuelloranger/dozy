//! Deferring on purpose (issues #4-#6): skip this version, snooze for a
//! dated while, pin a service until a date. Every action and every reversal
//! is journaled with the human actor and an optional reason; expiries are
//! journaled as Dozy's own decision. None of this crosses a hard stop: a
//! skipped/snoozed update cannot be applied until it is proposed again, a
//! pin never changes the lane, and the summarizer has no path here at all —
//! it can still only hold an update back.

use super::journal;
use crate::i18n::{fill, s};
use crate::store::{Actor, NewDecision, Pin, Update, action};
use crate::{App, notify, now};
use anyhow::{Result, anyhow, bail};

/// The snooze lengths the page offers (#5). Anything else is refused.
pub const SNOOZE_DAYS: [i64; 3] = [1, 7, 30];
/// A pin is a dated hold, not a disguised `never` lane (#6).
pub const PIN_MAX_DAYS: i64 = 90;
/// How long before a pin expires the owner is reminded.
pub const PIN_REMIND_WITHIN: i64 = 7 * 86400;

const DAY: i64 = 86400;

/// `2027-01-27` for an epoch second, in local time, for journal reasons and
/// notifications. The stored value stays an epoch; this is only display.
pub fn date_of(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// The coded part always, the owner's words after it: neither replaces the other.
fn coded(code: String, reason: Option<String>) -> String {
    match clean(reason) {
        Some(words) => format!("{code} — {words}"),
        None => code,
    }
}

/// The owner's optional reason, trimmed and bounded like force's.
fn clean(reason: Option<String>) -> Option<String> {
    reason.map(|r| r.trim().chars().take(500).collect::<String>()).filter(|r| !r.is_empty())
}

fn waiting_update(app: &App, id: i64) -> Result<Update> {
    app.store.update(id)?.ok_or_else(|| anyhow!("{}", s().api_unknown_update))
}

fn wrong_state(u: &Update) -> anyhow::Error {
    anyhow!("{}", fill(s().err_update_is, &[("id", u.id.to_string()), ("status", u.status.clone())]))
}

/// A reversal must not resurrect a stale proposal next to a newer waiting
/// one: the newer update is the decision to make now.
fn no_newer_waiting(app: &App, u: &Update) -> Result<()> {
    if app.store.pending_for(&u.key)?.is_some_and(|p| p.id != u.id) {
        bail!("{}", s().err_newer_waiting);
    }
    Ok(())
}

/// Skip this version (#4): this digest/tag is refused permanently, a newer
/// version is proposed normally, and unskip undoes it from history.
pub fn skip(app: &App, id: i64, actor: Actor, reason: Option<String>) -> Result<()> {
    let u = waiting_update(app, id)?;
    if !app.store.skip_update(id, now())? {
        return Err(wrong_state(&u));
    }
    let reason = clean(reason).unwrap_or_else(|| "skip this version".to_string());
    journal(app, NewDecision::new(action::SKIP, actor).update(id, &u.key).reason(reason));
    Ok(())
}

pub fn unskip(app: &App, id: i64, actor: Actor, reason: Option<String>) -> Result<()> {
    let u = waiting_update(app, id)?;
    if u.status != "skipped" {
        return Err(wrong_state(&u));
    }
    no_newer_waiting(app, &u)?;
    if !app.store.unskip_update(id, now())? {
        return Err(wrong_state(&u));
    }
    let reason = clean(reason).unwrap_or_else(|| "asked by the owner".to_string());
    journal(app, NewDecision::new(action::UNSKIP, actor).update(id, &u.key).reason(reason));
    Ok(())
}

/// Dated snooze (#5), the default defer action replacing the indefinite
/// hold: 1, 7 or 30 days, then it reappears on its own.
pub fn snooze(app: &App, id: i64, days: i64, actor: Actor, reason: Option<String>) -> Result<()> {
    if !SNOOZE_DAYS.contains(&days) {
        bail!("{}", s().api_snooze_days);
    }
    let u = waiting_update(app, id)?;
    let until = now() + days * DAY;
    if !app.store.snooze_update(id, until, now())? {
        return Err(wrong_state(&u));
    }
    let reason = coded(format!("snooze:{days}d"), reason);
    journal(app, NewDecision::new(action::SNOOZE, actor).update(id, &u.key).reason(reason));
    Ok(())
}

pub fn unsnooze(app: &App, id: i64, actor: Actor, reason: Option<String>) -> Result<()> {
    let u = waiting_update(app, id)?;
    if u.status != "snoozed" {
        return Err(wrong_state(&u));
    }
    no_newer_waiting(app, &u)?;
    if !app.store.unsnooze_update(id, "approval required", now())? {
        return Err(wrong_state(&u));
    }
    let reason = clean(reason).unwrap_or_else(|| "asked by the owner".to_string());
    journal(app, NewDecision::new(action::UNSNOOZE, actor).update(id, &u.key).reason(reason));
    Ok(())
}

/// Pin a service until a date (#6): mandatory expiry, at most 90 days,
/// enforced here on the server whatever the page sent. The lane is not
/// read, let alone changed.
pub fn pin(app: &App, key: &str, until: i64, actor: Actor, reason: Option<String>) -> Result<()> {
    let at = now();
    if until <= at {
        bail!("{}", s().api_pin_until);
    }
    if until > at + PIN_MAX_DAYS * DAY {
        bail!("{}", s().api_pin_too_long);
    }
    let reason = clean(reason);
    app.store.set_pin(key, until, reason.as_deref(), at)?;
    let journal_reason = coded(format!("pin until {}", date_of(until)), reason);
    journal(app, NewDecision::new(action::PIN, actor).service(key).reason(journal_reason));
    Ok(())
}

pub fn unpin(app: &App, key: &str, actor: Actor, reason: Option<String>) -> Result<()> {
    if app.store.clear_pin(key)?.is_none() {
        bail!("{}", fill(s().err_no_pin, &[("key", key.to_string())]));
    }
    let reason = clean(reason).unwrap_or_else(|| "asked by the owner".to_string());
    journal(app, NewDecision::new(action::UNPIN, actor).service(key).reason(reason));
    Ok(())
}

/// The pin in force for a service, if any (expired rows never count).
pub fn pinned(app: &App, key: &str) -> Result<Option<Pin>> {
    app.store.pin_for(key, now())
}

/// Sweeps what the clock ended: snoozes are proposed again, pins lapse.
/// Each expiry is journaled once (the store claims it), as Dozy's decision.
/// Called by the observer, the update run, and the pages, so an expired
/// deferral reappears on its own whichever wakes first.
pub fn expire_deferrals(app: &App) -> Result<()> {
    let at = now();
    for (u, superseded) in app.store.expire_snoozes(at)? {
        let reason = if superseded { "snooze expired, superseded by a newer update" } else { "snooze expired" };
        journal(app, NewDecision::new(action::UNSNOOZE, Actor::system()).update(u.id, &u.key).reason(reason));
    }
    for pin in app.store.expire_pins(at)? {
        journal(
            app,
            NewDecision::new(action::UNPIN, Actor::system())
                .service(&pin.key)
                .reason(format!("pin expired {}", date_of(pin.until))),
        );
    }
    Ok(())
}

/// Reminds the owner before a pin expires, through the usual notification
/// channels, once per pin. The daily digest repeats it in its window.
pub async fn remind_expiring_pins(app: &App) {
    // Nowhere to send: wait quietly for a channel. The badge, Home and the digest carry it.
    if app.config().ntfy.is_none() && app.store.push_subscription_count().is_ok_and(|n| n == 0) {
        return;
    }
    let at = now();
    let due = match app.store.pins_to_remind(at, PIN_REMIND_WITHIN) {
        Ok(due) => due,
        Err(e) => {
            eprintln!("pin reminders: {e:#}");
            return;
        }
    };
    for pin in due {
        match notify::pin_expiring(app, &pin).await {
            Ok(()) => {
                if let Err(e) = app.store.mark_pin_reminded(&pin, at) {
                    eprintln!("pin reminders: {e:#}");
                }
            }
            // Not delivered: tried again at the next cycle.
            Err(e) => eprintln!("pin reminder for {}: {e:#}", pin.key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snooze_lengths_and_pin_cap_are_the_documented_ones() {
        assert_eq!(SNOOZE_DAYS, [1, 7, 30]);
        assert_eq!(PIN_MAX_DAYS, 90);
        assert_eq!(PIN_REMIND_WITHIN, 7 * 86400);
    }

    #[test]
    fn reasons_are_trimmed_bounded_and_optional() {
        assert_eq!(clean(None), None);
        assert_eq!(clean(Some("  ".into())), None);
        assert_eq!(clean(Some(" freeze ".into())).as_deref(), Some("freeze"));
        assert_eq!(clean(Some("x".repeat(600))).unwrap().chars().count(), 500);
    }

    #[test]
    fn dates_render_as_iso_days() {
        // 2027-01-27T12:00:00Z; the local day may differ by timezone, the shape may not.
        let rendered = date_of(1_801_051_200);
        assert_eq!(rendered.len(), 10);
        assert!(rendered.starts_with("2027-01-2"), "{rendered}");
    }
}
