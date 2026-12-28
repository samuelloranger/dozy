//! Signature view: each update and its watch window on one shared time axis.

use super::layout::{clock, when};
use crate::notify::name;
use crate::store::Update;
use maud::{Html as Markup, html};

pub(super) fn night(updates: &[Update], checkpoints: &[i64], at: i64) -> Markup {
    let (low, high) = (at - 26 * 3600, at + 22 * 3600);
    let x = |t: i64| (t.clamp(low, high) - low) as f64 / (high - low) as f64 * 100.0;
    let span = |a: i64, b: i64| format!("left:{:.2}%;width:{:.2}%", x(a), (x(b) - x(a)).max(0.6));
    let window = *checkpoints.last().unwrap_or(&86400);
    let mut rows: Vec<&Update> = updates.iter().filter(|u| u.happened() && u.applied() && u.status != "superseded" && u.applied_at + window > low).collect();
    rows.sort_by_key(|u| u.applied_at);
    let skip = rows.len().saturating_sub(12);
    html! {
        section class="card night" {
            header { h2 { "La nuit" } span { "Chaque mise à jour et sa fenêtre de surveillance" } }
            @if rows.is_empty() {
                div class="empty" { b { "Rien à montrer" } "Aucune mise à jour vue dans les dernières 24 h." }
            }
            @for u in rows.iter().skip(skip) {
                @let end = u.applied_at + window;
                @let until = u.decided_at.unwrap_or(at).min(end).min(at);
                @let label = format!("{} : appliquée {}", name(&u.key), when(u.applied_at));
                a class="row" href=(format!("/update/{}", u.id)) title=(label) {
                    span class="nm" { (name(&u.key)) }
                    span class="track" {
                        i class="bar" style=(span(u.applied_at, until)) {}
                        @if u.status == "watching" && end > at { i class="bar future" style=(span(at, end)) {} }
                        @for offset in checkpoints.iter().take(checkpoints.len().saturating_sub(1)) {
                            @if u.applied_at + offset <= until {
                                i class="tick" style=(format!("left:{:.2}%", x(u.applied_at + offset))) {}
                            }
                        }
                        @match u.status.as_str() {
                            "ok" => i class="end pos" style=(format!("left:{:.2}%", x(end))) {},
                            "untested" | "stopped" => i class="end neu" style=(format!("left:{:.2}%", x(end.min(at)))) {},
                            "failed" => i class="end neg" style=(format!("left:{:.2}%", x(until))) {},
                            "watching" => i class="end open" style=(format!("left:{:.2}%", x(end))) {},
                            _ => {}
                        }
                        i class="nowline" style=(format!("left:{:.2}%", x(at))) {}
                    }
                }
            }
            @if !rows.is_empty() {
                div class="axis" aria-hidden="true" {
                    span {}
                    span class="track" {
                        span style=(format!("left:{:.2}%", x(at - 18 * 3600))) { (clock(at - 18 * 3600)) }
                        span style=(format!("left:{:.2}%", x(at))) { "Maintenant" }
                        span style=(format!("left:{:.2}%", x(at + 16 * 3600))) { (clock(at + 16 * 3600)) }
                    }
                }
                div class="legend" {
                    span { b {} "Surveillé" } span { b class="f" {} "Reste à surveiller" } span { b class="d" {} "Saine" }
                    span { b class="n" {} "Non testée" } span { b class="x" {} "Échec" }
                }
            }
        }
    }
}
