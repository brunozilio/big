use std::collections::HashMap;

use axum::Extension;
use axum::http::Request;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;
use serde_json::{Value, json};

use crate::auth::settings;
use crate::state::{Shared, held};

pub const LOOPBACK_ROUTE: &str = "/oauth/loopback/{port}/{*rest}";

fn loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

pub fn loopback(redirect: &str) -> Option<url::Url> {
    let parsed = url::Url::parse(redirect).ok()?;
    (parsed.scheme() == "http" && parsed.host_str().is_some_and(loopback_host)).then_some(parsed)
}

fn redirect_in(authorize: &str) -> Option<url::Url> {
    let parsed = url::Url::parse(authorize).ok()?;
    let redirect = parsed.query_pairs().find(|(key, _)| key == "redirect_uri").map(|(_, value)| value.into_owned())?;
    loopback(&redirect)
}

fn bare(url: &url::Url) -> String {
    let mut bare = url.clone();
    bare.set_query(None);
    bare.set_fragment(None);
    bare.to_string()
}

pub fn for_connector(port: u16, redirect: &str) -> Option<Value> {
    if settings::mode() != settings::Mode::Shared {
        return None;
    }
    let from = loopback(redirect)?;
    Some(json!({ "from": bare(&from), "to": format!("{}/oauth/callback", settings::public_base(port)) }))
}

fn state_in(url: &url::Url) -> Option<String> {
    url.query_pairs().find(|(key, _)| key == "state").map(|(_, state)| state.into_owned()).filter(|state| !state.is_empty())
}

fn key(port: u16, state: Option<&str>) -> String {
    state.map_or_else(|| format!("port {port}"), |state| format!("state {state}"))
}

pub fn for_ai(shared: &Shared, authorize: &str) -> Option<Value> {
    if settings::mode() != settings::Mode::Shared {
        return None;
    }
    let port = shared.port;
    let from = redirect_in(authorize)?;
    let listening = from.port_or_known_default()?;
    held(&shared.relayed).insert(listening);
    let state = url::Url::parse(authorize).ok().and_then(|url| state_in(&url));
    if let Err(error) = shared.flows.relays(&key(listening, state.as_deref())) {
        tracing::warn!(message = %error.message, "where a sign-in comes back to could not be kept for the other servers");
    }
    let path = from.path().trim_start_matches('/');
    let to = format!("{}/oauth/loopback/{listening}/{path}", settings::public_base(port));
    Some(json!({ "from": bare(&from), "to": to }))
}

pub fn forget(shared: &Shared, authorize: &str) {
    if let Some(port) = redirect_in(authorize).and_then(|url| url.port_or_known_default()) {
        held(&shared.relayed).remove(&port);
    }
}

fn listening(shared: &Shared, port: u16) -> bool {
    held(&shared.relayed).contains(&port)
}

async fn returned_there(
    ctx: &crate::state::Ctx,
    person: &Principal,
    path: &str,
    server: &str,
) -> Response {
    let Some(together) = ctx.backend.peers.together() else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(request) = Request::builder().uri(path).body(Body::empty()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match together.forwarded(server, Some(person), request).await {
        Ok(response) => response,
        Err(away) => crate::error::ApiError::from(away).into_response(),
    }
}

pub async fn returned(
    State(ctx): State<crate::state::Ctx>,
    Extension(person): Extension<Principal>,
    forwarded: Option<Extension<crate::peers::Forwarded>>,
    Path(params): Path<HashMap<String, String>>,
    uri: axum::http::Uri,
) -> Response {
    let port = params.get("port").and_then(|port| port.parse::<u16>().ok());
    let Some(port) = port.filter(|_| crate::scope::is_admin(&ctx, &person)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let query = uri.query().map(|query| format!("?{query}")).unwrap_or_default();
    let state = url::Url::parse(&format!("http://loopback/{query}")).ok().and_then(|url| state_in(&url));
    let there = match forwarded {
        Some(_) => None,
        None => ctx.flows.relayed_by(&key(port, state.as_deref())),
    };
    if let Some(server) = there {
        let path = uri.path_and_query().map_or_else(String::new, |path| path.as_str().to_owned());
        return returned_there(&ctx, &person, &path, &server).await;
    }
    if !listening(&ctx, port) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let rest = params.get("rest").map(String::as_str).unwrap_or_default();
    let target = format!("http://127.0.0.1:{port}/{rest}{query}");
    let Ok(client) = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build() else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    match client.get(&target).send().await {
        Ok(answer) => answered(answer).await,
        Err(error) => (StatusCode::BAD_GATEWAY, error.to_string()).into_response(),
    }
}

async fn answered(answer: reqwest::Response) -> Response {
    let status = StatusCode::from_u16(answer.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let kind = answer.headers().get(CONTENT_TYPE.as_str()).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let location = answer.headers().get(LOCATION.as_str()).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let body = answer.bytes().await.unwrap_or_default();
    let mut response = Response::builder().status(status);
    if let Some(kind) = kind {
        response = response.header(CONTENT_TYPE, kind);
    }
    if let Some(location) = location
        .filter(|location| !location.starts_with("http://127.0.0.1") && !location.starts_with("http://localhost"))
    {
        response = response.header(LOCATION, location);
    }
    response.body(Body::from(body)).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_http_loopback_redirect_is_relayed() {
        assert!(loopback("http://127.0.0.1:7420/oauth/callback").is_some());
        assert!(loopback("http://localhost:1455/auth/callback").is_some());
        assert!(loopback("https://127.0.0.1:7420/cb").is_none());
        assert!(loopback("http://app.example.com/oauth/callback").is_none());
        let authorize = "https://idp.example.com/authorize?client_id=x&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&state=s";
        let found = redirect_in(authorize).map(|url| bare(&url));
        assert_eq!(found.as_deref(), Some("http://localhost:1455/auth/callback"));
        let only_port = "https://app.relay.test/signin?redirect_uri=http%3A%2F%2Flocalhost%3A49153&state=s";
        assert_eq!(redirect_in(only_port).map(|url| bare(&url)).as_deref(), Some("http://localhost:49153/"));
    }
}
