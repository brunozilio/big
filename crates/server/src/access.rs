use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;

pub async fn logged(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let matched = request.extensions().get::<MatchedPath>().map(|matched| matched.as_str().to_owned());
    let path = shown(request.uri().path(), matched.as_deref());
    let response = next.run(request).await;
    let status = response.status().as_u16();
    told(&method, &path, status, started.elapsed().as_millis() as u64);
    response
}

const HIDDEN: &str = "***";
const SECRET_NAMES: [&str; 6] = ["token", "code", "secret", "ticket", "password", "state"];
const LONG: usize = 32;

fn secret_place(place: &str) -> bool {
    let name = place.strip_prefix('{').and_then(|name| name.strip_suffix('}')).unwrap_or_default();
    SECRET_NAMES.iter().any(|secret| name == *secret || name.ends_with(&format!("_{secret}")))
}

fn looks_secret(piece: &str) -> bool {
    piece.len() >= LONG && piece.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.~=%".contains(letter))
}

fn shown(path: &str, matched: Option<&str>) -> String {
    let known = matched.filter(|matched| !matched.contains("{*"));
    let mut places = known.unwrap_or_default().split('/');
    let pieces = path.split('/').map(|piece| {
        let secret = match (known, places.next()) {
            (Some(_), Some(place)) => secret_place(place),
            (Some(_), None) => false,
            (None, _) => looks_secret(piece),
        };
        if secret { HIDDEN } else { piece }
    });
    pieces.collect::<Vec<_>>().join("/")
}

fn told(method: &Method, path: &str, status: u16, duration_ms: u64) {
    let level = level(method, path, status);
    let method = method.as_str();
    match level {
        Level::Failed => {
            tracing::event!(target: "audit", tracing::Level::ERROR, http.request.method = method, url.path = path, http.response.status_code = status, duration_ms, outcome = "failure", "http.server.request")
        }
        Level::Refused => {
            tracing::event!(target: "audit", tracing::Level::WARN, http.request.method = method, url.path = path, http.response.status_code = status, duration_ms, outcome = "failure", "http.server.request")
        }
        Level::Changed => {
            tracing::event!(target: "audit", tracing::Level::INFO, http.request.method = method, url.path = path, http.response.status_code = status, duration_ms, outcome = "success", "http.server.request")
        }
        Level::Read => {
            tracing::event!(target: "audit", tracing::Level::DEBUG, http.request.method = method, url.path = path, http.response.status_code = status, duration_ms, outcome = "success", "http.server.request")
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Level {
    Failed,
    Refused,
    Changed,
    Read,
}

fn level(method: &Method, path: &str, status: u16) -> Level {
    match status {
        500.. => Level::Failed,
        400.. => Level::Refused,
        _ if path == crate::browser_devices::REPLY || path == crate::peers::BROWSER => Level::Read,
        _ if method == Method::GET || method == Method::HEAD || method == Method::OPTIONS => Level::Read,
        _ => Level::Changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_in_an_address_is_not_written_down() {
        let code = shown("/api/account/device-requests/ABCD-1234", Some("/api/account/device-requests/{code}"));
        assert_eq!(code, "/api/account/device-requests/***");
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let old = format!("/api/git/credentials/{token}");
        assert_eq!(shown(&old, Some("/api/{*rest}")), "/api/git/credentials/***");
        assert_eq!(shown(&old, None), "/api/git/credentials/***");
        assert_eq!(shown("/api/hooks/x1/end", Some("/api/hooks/{reply_token}/end")), "/api/hooks/***/end");
        let item = "/api/items/0123456789abcdef0123456789abcdef/rerun";
        assert_eq!(shown(item, Some("/api/items/{id}/rerun")), item);
        assert_eq!(shown("/api/nothing", None), "/api/nothing");
    }

    #[test]
    fn reads_are_quieter_than_changes_and_failures_are_loudest() {
        assert_eq!(level(&Method::GET, "/api/items", 200), Level::Read);
        assert_eq!(level(&Method::POST, "/api/items", 201), Level::Changed);
        assert_eq!(level(&Method::GET, "/api/items", 404), Level::Refused);
        assert_eq!(level(&Method::DELETE, "/api/items", 503), Level::Failed);
        assert_eq!(level(&Method::POST, crate::browser_devices::REPLY, 204), Level::Read);
        assert_eq!(level(&Method::POST, crate::peers::BROWSER, 200), Level::Read);
        assert_eq!(level(&Method::POST, crate::peers::BROWSER, 403), Level::Refused);
        assert_eq!(level(&Method::POST, crate::browser_devices::REPLY, 401), Level::Refused);
    }
}
