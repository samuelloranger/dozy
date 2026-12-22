//! Style, icon and fonts, built into the binary. Browsers keep them, so that moving between pages
//! never draws the text in another font first.

use super::security::hex;
use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use maud::{Html as Markup, html};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

const STYLE: &str = include_str!("../../assets/style.css");
const OWL: &str = include_str!("../../assets/owl.svg");
/// Kept for a year under this name: a different font needs a different name.
const FONTS: [(&str, &[u8]); 3] = [
    ("plex-400.woff2", include_bytes!("../../assets/fonts/plex-400.woff2")),
    ("plex-500.woff2", include_bytes!("../../assets/fonts/plex-500.woff2")),
    ("plex-600.woff2", include_bytes!("../../assets/fonts/plex-600.woff2")),
];

/// `private`: the pages sit behind a login, no shared cache should hold them.
const KEEP: &str = "private, max-age=31536000, immutable";

fn asset(kind: &'static str, bytes: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, KEEP)], bytes).into_response()
}

pub(super) async fn style() -> Response {
    asset("text/css", STYLE.as_bytes())
}

pub(super) async fn owl() -> Response {
    asset("image/svg+xml", OWL.as_bytes())
}

pub(super) async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => asset("font/woff2", bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The address carries the content's fingerprint: a new version of Dozy is seen at once.
fn versioned(path: &str, content: &str) -> String {
    format!("{path}?v={}", &hex(&Sha256::digest(content.as_bytes()))[..12])
}

pub(super) fn owl_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| versioned("/assets/owl.svg", OWL))
}

fn style_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| versioned("/assets/style.css", STYLE))
}

/// The style sheet, and the fonts asked for before it so that the first paint already has them.
pub(super) fn head_links() -> Markup {
    html! {
        @for (name, _) in FONTS {
            link rel="preload" href=(format!("/assets/{name}")) as="font" type="font/woff2" crossorigin;
        }
        link rel="stylesheet" href=(style_url());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_are_kept_and_their_address_follows_their_content() {
        let response = asset("text/css", b"a{}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], KEEP);
        assert_ne!(versioned("/s", "a{}"), versioned("/s", "b{}"));
        assert!(head_links().into_string().contains(style_url()));
    }
}
