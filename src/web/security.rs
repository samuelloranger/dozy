//! What stands in front of the pages: the login header, response headers and the form token.

use super::shell::error;
use crate::i18n::s;
use crate::App;
use crate::store::Actor;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use sha2::{Digest, Sha256};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::io::Read;
use std::sync::{Arc, OnceLock};

pub(super) async fn require_login(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if !through_proxy(app.config().auth_header.as_deref(), app.proxy_secret.as_deref(), request.headers()) {
        return (StatusCode::UNAUTHORIZED, s().api_login_proxy).into_response();
    }
    next.run(request).await
}

const PROXY_HEADER: &str = "x-dozy-proxy";

fn through_proxy(login: Option<&str>, secret: Option<&str>, headers: &HeaderMap) -> bool {
    let logged_in = login.is_none_or(|name| headers.get(name).is_some_and(|v| !v.is_empty()));
    // Digests are compared, so the time taken says nothing about the secret.
    let vouched = secret.is_none_or(|secret| {
        headers.get(PROXY_HEADER).is_some_and(|v| Sha256::digest(v.as_bytes()) == Sha256::digest(secret.as_bytes()))
    });
    logged_in && vouched
}

pub(super) async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self'; font-src 'self'; manifest-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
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

/// Who is acting, for the decisions audit: the proxy-auth identity when the
/// login header carries one, plain "human" otherwise. Never the proxy secret.
pub(super) fn actor(app: &App, headers: &HeaderMap) -> Actor {
    let name = app
        .config()
        .auth_header
        .as_deref()
        // Such a header carries the credential itself, not a name.
        .filter(|header| !["authorization", "proxy-authorization", "cookie"].contains(&header.to_ascii_lowercase().as_str()))
        .and_then(|header| headers.get(header))
        .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(100).collect());
    Actor::human(name)
}

const TOKEN_HEADER: &str = "x-dozy-csrf";

/// The answer to a request that changes something without this process's token.
pub(super) fn refused(headers: &HeaderMap) -> Option<Response> {
    (headers.get(TOKEN_HEADER).is_none_or(|v| v.as_bytes() != csrf().as_bytes()))
        .then(|| error(StatusCode::FORBIDDEN, s().api_reload))
}

/// What the API answers is only true now.
pub(super) async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_needs_the_token_of_this_process() {
        let mut headers = HeaderMap::new();
        assert!(refused(&headers).is_some());
        headers.insert(TOKEN_HEADER, "wrong".parse().unwrap());
        assert!(refused(&headers).is_some());
        headers.insert(TOKEN_HEADER, csrf().parse().unwrap());
        assert!(refused(&headers).is_none());
    }

    #[test]
    fn a_forged_login_header_is_not_enough() {
        let headers = |pairs: &[(&'static str, &str)]| {
            let mut map = HeaderMap::new();
            for (name, value) in pairs {
                map.insert(*name, value.parse().unwrap());
            }
            map
        };
        let gate = |h: &HeaderMap| through_proxy(Some("Remote-User"), Some("s3cret"), h);
        assert!(!gate(&headers(&[("remote-user", "me")])));
        assert!(!gate(&headers(&[("remote-user", "me"), (PROXY_HEADER, "wrong")])));
        assert!(!gate(&headers(&[(PROXY_HEADER, "s3cret")])));
        assert!(gate(&headers(&[("remote-user", "me"), (PROXY_HEADER, "s3cret")])));
    }
}
