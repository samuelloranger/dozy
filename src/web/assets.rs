//! The document, script, style, icon, manifest, service worker and fonts, built into the binary.
//! Browsers keep them, so that moving between pages never draws the text in another font first.

use super::security::hex;
use crate::i18n::{language, s};
use crate::App;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const SCRIPT: &str = include_str!(concat!(env!("OUT_DIR"), "/ui/app.js"));
const STYLE: &str = include_str!("../../assets/style.css");
const OWL: &str = include_str!("../../assets/owl.svg");
const SW: &str = include_str!("../../assets/sw.js");
const ICON_APPLE: &[u8] = include_bytes!("../../assets/icons/apple-touch-icon.png");
const ICON_192: &[u8] = include_bytes!("../../assets/icons/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../../assets/icons/icon-512.png");
const ICON_MASKABLE: &[u8] = include_bytes!("../../assets/icons/icon-maskable-512.png");
/// Kept for a year under this name: a different font needs a different name.
const FONTS: [(&str, &[u8]); 3] = [
    ("plex-400.woff2", include_bytes!("../../assets/fonts/plex-400.woff2")),
    ("plex-500.woff2", include_bytes!("../../assets/fonts/plex-500.woff2")),
    ("plex-600.woff2", include_bytes!("../../assets/fonts/plex-600.woff2")),
];

/// `private`: the pages sit behind a login, no shared cache should hold them.
const KEEP: &str = "private, max-age=31536000, immutable";
const RECENT: &str = "private, no-cache";

fn asset(kind: &'static str, bytes: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, KEEP)], bytes).into_response()
}

pub(super) async fn script() -> Response {
    asset("text/javascript", SCRIPT.as_bytes())
}

pub(super) async fn style() -> Response {
    asset("text/css", STYLE.as_bytes())
}

pub(super) async fn owl() -> Response {
    asset("image/svg+xml", OWL.as_bytes())
}

pub(super) async fn sw() -> Response {
    // The offline page is the one text the service worker itself shows.
    let body = SW.replace("__DOZY_LANG__", language()).replace("__DOZY_OFFLINE__", s().offline);
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, RECENT)], body).into_response()
}

fn icon_bytes(name: &str) -> Option<&'static [u8]> {
    match name {
        "icon-192.png" => Some(ICON_192),
        "icon-512.png" => Some(ICON_512),
        "icon-maskable-512.png" => Some(ICON_MASKABLE),
        "apple-touch-icon.png" => Some(ICON_APPLE),
        _ => None,
    }
}

pub(super) async fn icon(Path(file): Path<String>) -> Response {
    match icon_bytes(&file) {
        Some(bytes) => asset("image/png", bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) async fn apple_icon() -> Response {
    asset("image/png", ICON_APPLE)
}

pub(super) async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => asset("font/woff2", bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The address carries the content's fingerprint: a new version of Dozy is seen at once.
fn versioned(path: &str, content: &str) -> String {
    versioned_bytes(path, content.as_bytes())
}

fn versioned_bytes(path: &str, content: &[u8]) -> String {
    format!("{path}?v={}", &hex(&Sha256::digest(content))[..12])
}

pub(super) async fn manifest(State(app): State<Arc<App>>) -> Response {
    let manifest = manifest_json(&app.config().language);
    ([(header::CONTENT_TYPE, "application/manifest+json; charset=utf-8"), (header::CACHE_CONTROL, RECENT)], manifest)
        .into_response()
}

fn manifest_json(language: &str) -> String {
    let fr = language == "fr";
    let apple = versioned_bytes("/assets/icons/apple-touch-icon.png", ICON_APPLE);
    let icon192 = versioned_bytes("/assets/icons/icon-192.png", ICON_192);
    let icon512 = versioned_bytes("/assets/icons/icon-512.png", ICON_512);
    let maskable = versioned_bytes("/assets/icons/icon-maskable-512.png", ICON_MASKABLE);
    json!({
        "name": if fr { "Dozy — mises à jour du homelab" } else { "Dozy — homelab updates" },
        "short_name": "Dozy",
        "description": if fr { "Dozy surveille les mises à jour et la santé des services du homelab." } else { "Dozy watches homelab service updates and health." },
        "lang": language,
        "dir": "ltr",
        "id": "/",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "background_color": "#eef4f4",
        "theme_color": "#14303a",
        "prefer_related_applications": false,
        "icons": [
            { "src": icon192, "sizes": "192x192", "type": "image/png", "purpose": "any" },
            { "src": icon512, "sizes": "512x512", "type": "image/png", "purpose": "any" },
            { "src": maskable, "sizes": "512x512", "type": "image/png", "purpose": "maskable" },
            { "src": apple, "sizes": "180x180", "type": "image/png", "purpose": "any" }
        ],
        "shortcuts": [
            { "name": if fr { "Mises à jour" } else { "Updates" }, "short_name": if fr { "Mises à jour" } else { "Updates" }, "url": "/updates" },
            { "name": "Services", "short_name": "Services", "url": "/services" },
            { "name": if fr { "Réglages" } else { "Settings" }, "short_name": if fr { "Réglages" } else { "Settings" }, "url": "/settings" }
        ]
    })
    .to_string()
}

/// The only document: it names the current script and style, so it is never kept.
pub(super) async fn index(State(app): State<Arc<App>>) -> Response {
    let page = document(&app.config().language);
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, RECENT)], page)
        .into_response()
}

/// The fonts are asked for before the style sheet, so that the first paint already has them.
fn document(language: &str) -> String {
    let description = if language == "fr" { "Dozy surveille les mises à jour et la santé des services du homelab." } else { "Dozy watches homelab service updates and health." };
    let fonts: String = FONTS
        .iter()
        .map(|(name, _)| format!("<link rel=\"preload\" href=\"/assets/{name}\" as=\"font\" type=\"font/woff2\" crossorigin>"))
        .collect();
    let owl = versioned("/assets/owl.svg", OWL);
    let apple = versioned_bytes("/apple-touch-icon.png", ICON_APPLE);
    let icon192 = versioned_bytes("/assets/icons/icon-192.png", ICON_192);
    let style = versioned("/assets/style.css", STYLE);
    let script = versioned("/assets/app.js", SCRIPT);
    format!(
        "<!DOCTYPE html><html lang=\"{language}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <meta name=\"theme-color\" content=\"#14303a\">\
         <meta name=\"theme-color\" media=\"(prefers-color-scheme: light)\" content=\"#eef4f4\">\
         <meta name=\"theme-color\" media=\"(prefers-color-scheme: dark)\" content=\"#0b0e0f\">\
         <meta name=\"description\" content=\"{description}\">\
         <meta name=\"mobile-web-app-capable\" content=\"yes\">\
         <meta name=\"apple-mobile-web-app-capable\" content=\"yes\">\
         <meta name=\"apple-mobile-web-app-status-bar-style\" content=\"default\">\
         <meta name=\"apple-mobile-web-app-title\" content=\"Dozy\">\
         <title>Dozy</title>\
         <link rel=\"manifest\" href=\"/manifest.webmanifest\">\
         <link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"{apple}\">\
         <link rel=\"icon\" href=\"{owl}\" type=\"image/svg+xml\">\
         <link rel=\"icon\" type=\"image/png\" sizes=\"192x192\" href=\"{icon192}\">\
         {fonts}<link rel=\"stylesheet\" href=\"{style}\">\
         <script type=\"module\" src=\"{script}\"></script></head><body></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_are_kept_and_their_address_follows_their_content() {
        let response = asset("text/css", b"a{}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], KEEP);
        assert_ne!(versioned("/s", "a{}"), versioned("/s", "b{}"));
        assert!(document("en").contains(&versioned("/assets/app.js", SCRIPT)));
    }

    #[test]
    fn the_document_and_manifest_are_an_installable_pwa() {
        let page = document("fr");
        assert!(page.contains("<html lang=\"fr\">"));
        for needle in [
            "rel=\"manifest\"",
            "name=\"apple-mobile-web-app-capable\"",
            "name=\"apple-mobile-web-app-title\" content=\"Dozy\"",
            "rel=\"apple-touch-icon\"",
            "name=\"theme-color\"",
            "viewport-fit=cover",
        ] {
            assert!(page.contains(needle), "missing {needle}");
        }
        let manifest: serde_json::Value = serde_json::from_str(&manifest_json("en")).unwrap();
        assert_eq!(manifest["lang"], "en");
        assert_eq!(manifest["shortcuts"][2]["name"], "Settings");
        assert_eq!(manifest["display"], "standalone");
        assert_eq!(manifest["start_url"], "/");
        assert_eq!(manifest["scope"], "/");
        assert_eq!(manifest["icons"].as_array().unwrap().len(), 4);
        assert!(manifest["icons"][2]["purpose"] == "maskable");
        assert!(manifest["icons"][0]["src"].as_str().unwrap().starts_with("/assets/icons/icon-192.png?v="));
        assert!(SW.contains("__DOZY_OFFLINE__") && SW.contains("__DOZY_LANG__"));
        assert!(SW.contains("addEventListener('push'"));
        assert!(SW.contains("addEventListener('notificationclick'"));
        assert_eq!(icon_bytes("icon-192.png").unwrap()[..4], [0x89, b'P', b'N', b'G']);
    }
}
