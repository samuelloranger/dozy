//! What stands in front of the pages: the login header, response headers and the form token.

use crate::App;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use maud::{Html as Markup, html};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, OnceLock};

pub(super) async fn require_login(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if let Some(name) = &app.config.auth_header
        && request.headers().get(name.as_str()).is_none_or(|v| v.is_empty())
    {
        return (StatusCode::UNAUTHORIZED, "Log in through the reverse proxy.").into_response();
    }
    next.run(request).await
}

pub(super) async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self'; font-src 'self'; \
             base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// Random per process: a form from another site cannot know it.
pub(super) fn csrf() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let mut bytes = [0u8; 24];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .expect("reading /dev/urandom");
        hex(&bytes)
    })
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The hidden field every form carries.
pub(super) fn token() -> Markup {
    html! { input type="hidden" name="csrf" value=(csrf()); }
}

/// The answer to a form that does not carry this process's token.
pub(super) fn refused(form: &HashMap<String, String>) -> Option<Response> {
    (form.get("csrf").map_or("", |v| v.trim()) != csrf())
        .then(|| (StatusCode::FORBIDDEN, "Recharge la page puis recommence.").into_response())
}
