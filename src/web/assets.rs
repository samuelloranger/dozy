//! Style, icon and fonts, built into the binary.

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

pub(super) const STYLE: &str = include_str!("../../assets/style.css");
pub(super) const OWL: &str = include_str!("../../assets/owl.svg");
const FONTS: [(&str, &[u8]); 3] = [
    ("plex-400.woff2", include_bytes!("../../assets/fonts/plex-400.woff2")),
    ("plex-500.woff2", include_bytes!("../../assets/fonts/plex-500.woff2")),
    ("plex-600.woff2", include_bytes!("../../assets/fonts/plex-600.woff2")),
];

pub(super) async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => ([(header::CONTENT_TYPE, "font/woff2")], *bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
