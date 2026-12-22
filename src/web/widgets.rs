//! Tables, tabs, buttons and form fields.

use super::layout::{pill, when};
use super::security::csrf;
use crate::notify::{name, version};
use crate::policy::Lane;
use crate::store::{Deploy, Update};
use maud::{Html as Markup, html};

pub(super) fn button(id: i64, action: &str, label: &str, primary: bool) -> Markup {
    html! {
        form method="post" action=(format!("/update/{id}/{action}")) {
            input type="hidden" name="csrf" value=(csrf());
            button class=(if primary { "btn primary" } else { "btn" }) type="submit" { (label) }
        }
    }
}

pub(super) fn deploy_table(deploys: &[Deploy]) -> Markup {
    html! {
        table {
            thead { tr { th { "Application" } th { "Résultat" } th { "Quand" } th { "Détail" } } }
            tbody {
                @for d in deploys {
                    tr {
                        td { b { (&d.name) } }
                        td {
                            @match d.outcome.as_deref() {
                                Some("ok") => span class="pill pos" { "Déployé" },
                                Some("unchanged") => span class="pill warn" { "Rien n’a changé" },
                                Some("failed") => span class="pill neg" { "Échec" },
                                _ => span class="pill" { "En cours" },
                            }
                        }
                        td data-l="Quand" { (when(d.at)) }
                        td data-l="Détail" { (d.detail.as_deref().unwrap_or("")) }
                    }
                }
            }
        }
    }
}

pub(super) fn search(action: &str, tab: &str, q: &str) -> Markup {
    html! {
        form method="get" action=(action) class="find" {
            input type="hidden" name="tab" value=(tab);
            input type="search" name="q" value=(q) placeholder="Chercher un service…" aria-label="Chercher un service";
            button class="btn" type="submit" { "Chercher" }
        }
    }
}

pub(super) fn update_table(updates: &[&Update]) -> Markup {
    html! {
        table {
            thead { tr { th { "Service" } th { "État" } th { "Version" } th { "Quand" } } }
            tbody {
                @for u in updates {
                    tr {
                        td { b { a href=(format!("/update/{}", u.id)) { (name(&u.key)) } } }
                        td { (pill(if u.scheduled() { "scheduled" } else { &u.status })) }
                        td data-l="Version" class="mono" { (version(u)) }
                        td data-l="Quand" { (when(u.applied_at)) }
                    }
                }
            }
        }
    }
}

pub(super) fn tabs(base: &str, active: &str, entries: &[(&str, &str)]) -> Markup {
    html! {
        nav class="tabs" {
            @for (key, label) in entries {
                a href=(format!("{base}?tab={key}")) aria-current=[(*key == active).then_some("page")] { (label) }
            }
        }
    }
}

pub(super) fn select(id: &str, label: &str, current: &str, options: &[(&str, &str)]) -> Markup {
    html! {
        div class="f" {
            label for=(id) { (label) }
            select id=(id) name=(id) {
                @for (value, text) in options {
                    option value=(value) selected[*value == current] { (text) }
                }
            }
        }
    }
}

pub(super) fn input(id: &str, label: &str, value: &str, hint: &str) -> Markup {
    html! {
        div class="f" {
            label for=(id) { (label) }
            input id=(id) name=(id) value=(value) spellcheck="false" autocomplete="off";
            @if !hint.is_empty() { span class="note" { (hint) } }
        }
    }
}

pub(super) const LANES: [(&str, &str); 3] =
    [("auto", "Appliquer toute seule"), ("ask", "Attendre mon OK"), ("never", "Ne jamais toucher")];

pub(super) fn lane_code(lane: Lane) -> &'static str {
    match lane {
        Lane::Auto => "auto",
        Lane::Ask => "ask",
        Lane::Never => "never",
    }
}
