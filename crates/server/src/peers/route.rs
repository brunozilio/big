use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;

use super::places::At;
use super::{Together, proxy, retry, sign};
use crate::error::{ApiError, ApiResult, said};
use crate::state::Ctx;

pub const DISCOVERY: &str = "~permissions";
pub const PREFIX: &str = "/api/peers/";
pub const LEAVES: &str = "x-peer-leaves";
const LEAVING: Duration = Duration::from_secs(5);
const LOOKED_AGAIN: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub person: Option<Principal>,
}

fn forged() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "not_a_server",
        said(
            "This request did not come from another server of this app.",
            "Esta solicitud no vino de otro servidor de esta app.",
            "Este pedido não veio de outro servidor deste app.",
        ),
    )
}

fn signed(request: &Request) -> bool {
    request.headers().contains_key(sign::SIGNATURE)
}

pub async fn received(State(ctx): State<Ctx>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    if !signed(&request) {
        let marks: Vec<HeaderName> =
            request.headers().keys().filter(|name| name.as_str().starts_with(sign::PREFIX)).cloned().collect();
        for name in marks {
            request.headers_mut().remove(name);
        }
        return if path.starts_with(PREFIX) { forged().into_response() } else { next.run(request).await };
    }
    match checked(&ctx, request).await {
        Ok(request) => next.run(request).await,
        Err(refused) => refused.into_response(),
    }
}

async fn checked(ctx: &Ctx, request: Request) -> ApiResult<Request> {
    let together = ctx.backend.peers.together().ok_or_else(forged)?;
    let key = together.key().ok_or_else(forged)?;
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().map_or_else(String::new, |path| path.as_str().to_owned());
    let refused = |reason: &str| {
        tracing::warn!(target: "audit", path, reason, outcome = "failure", "peers.refused");
        forged()
    };
    let verified = sign::verified(&key, (&together.id, together.clock()), &together.nonces, &parts.headers, (&parts.method, &path));
    let digest = verified.map_err(refused)?;
    let bytes = to_bytes(body, proxy::MOST_BYTES).await.map_err(|error| ApiError::bad(error.to_string()))?;
    if !sign::holds(&digest, &bytes) {
        return Err(refused("the body is not the one that was signed"));
    }
    let mark = HeaderValue::from_str(&together.verified).map_err(ApiError::failed)?;
    parts.headers.insert(HeaderName::from_static(sign::VERIFIED), mark);
    parts.extensions.insert(Forwarded { person: sign::person_in(&parts.headers) });
    Ok(Request::from_parts(parts, Body::from(bytes)))
}

#[derive(Debug, PartialEq, Eq)]
enum Wanted<'a> {
    Session { id: &'a str, starts: bool },
    Line(&'a str),
}

fn wanted<'a>(method: &Method, path: &'a str) -> Option<Wanted<'a>> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let changes = *method == Method::POST;
    match parts.as_slice() {
        ["api", "sessions", id, "messages"] if changes => Some(Wanted::Session { id, starts: true }),
        ["api", "sessions", id, "respond" | "stop"] | ["api", "sessions", id, "jobs", _, "stop"] if changes => {
            Some(Wanted::Session { id, starts: false })
        }
        ["api", "sessions", id, "screens", ..] => Some(Wanted::Session { id, starts: false }),
        ["api", "permissions", "discover"] => Some(Wanted::Session { id: DISCOVERY, starts: changes }),
        ["api", "terminal", id]
        | ["api", "terminal", id, "events" | "commands"]
        | ["api", "terminal", id, "calls", _] => Some(Wanted::Line(id)),
        _ => None,
    }
}

pub async fn routed(State(ctx): State<Ctx>, request: Request, next: Next) -> Response {
    let Some(together) = ctx.backend.peers.together().cloned() else { return next.run(request).await };
    let path = request.uri().path().to_owned();
    let Some(wanted) = wanted(request.method(), &path) else { return next.run(request).await };
    if matches!(wanted, Wanted::Line(_)) && let Err(refused) = crate::terminal::admitted(&ctx, request.headers()) {
        return refused.into_response();
    }
    match wanted {
        Wanted::Session { id, starts: true } => {
            let id = id.to_owned();
            begun(&ctx, &together, &id, (request, next)).await
        }
        Wanted::Session { id, starts: false } => {
            let (asking, id) = (Arc::clone(&together), id.to_owned());
            let found = crate::sessions::blocking(move || asking.session(&id)).await;
            passed(&ctx, &together, found, (request, next)).await
        }
        Wanted::Line(id) => {
            let (asking, id) = (Arc::clone(&together), id.to_owned());
            let found = crate::sessions::blocking(move || asking.line(&id)).await;
            passed(&ctx, &together, found, (request, next)).await
        }
    }
}

async fn passed(
    ctx: &Ctx,
    together: &Arc<Together>,
    found: ApiResult<At>,
    (request, next): (Request, Next),
) -> Response {
    let to = match found {
        Ok(At::There(to)) => to,
        Ok(At::Here | At::Nobody) => return next.run(request).await,
        Err(error) => return error.into_response(),
    };
    if request.extensions().get::<Forwarded>().is_some() {
        return retry().into_response();
    }
    let path = request.uri().path();
    let person = request.extensions().get::<Principal>().cloned();
    let events = path.ends_with("/events") || (request.method() == Method::GET && path.contains("/screens/"));
    let headers = request.headers().clone();
    match together.forwarded(&to, person.as_ref(), request).await {
        Ok(response) if events => crate::auth::session::lasting(ctx, &headers, response),
        Ok(response) => response,
        Err(away) => ApiError::from(away).into_response(),
    }
}

async fn placed(ctx: &Ctx, together: &Arc<Together>, id: &str) -> ApiResult<At> {
    let (ctx, asking, id) = (Arc::clone(ctx), Arc::clone(together), id.to_owned());
    crate::sessions::blocking(move || {
        if !ctx.drain.began() {
            return asking.settled(&id);
        }
        if id == DISCOVERY {
            return asking.session(&id);
        }
        if ctx.chats.running(&id) {
            return Ok(At::Here);
        }
        asking.left(&id);
        match asking.session(&id)? {
            At::Nobody => Ok(asking.standing_in().map_or(At::Nobody, At::There)),
            found => Ok(found),
        }
    })
    .await
}

async fn begun(ctx: &Ctx, together: &Arc<Together>, id: &str, (request, next): (Request, Next)) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = match to_bytes(body, proxy::MOST_BYTES).await {
        Ok(bytes) => bytes,
        Err(error) => return ApiError::bad(error.to_string()).into_response(),
    };
    let give_up = Instant::now() + LEAVING;
    loop {
        let request = Request::from_parts(parts.clone(), Body::from(bytes.clone()));
        let found = placed(ctx, together, id).await;
        let elsewhere = matches!(found, Ok(At::There(_))) && !parts.extensions.get::<Forwarded>().is_some();
        let response = passed(ctx, together, found, (request, next.clone())).await;
        let leaving = elsewhere && response.headers().contains_key(LEAVES);
        if !leaving || ctx.drain.began() || Instant::now() >= give_up {
            return unmarked(response);
        }
        tokio::time::sleep(LOOKED_AGAIN).await;
    }
}

fn unmarked(mut response: Response) -> Response {
    response.headers_mut().remove(LEAVES);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_acts_on_a_running_conversation_or_terminal_goes_to_its_server() {
        let session = |starts| Some(Wanted::Session { id: "s1", starts });
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/messages"), session(true));
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/stop"), session(false));
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/respond"), session(false));
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/jobs/j1/stop"), session(false));
        assert_eq!(wanted(&Method::GET, "/api/sessions/s1/screens/x"), session(false));
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/screens/x/focus"), session(false));
        assert_eq!(wanted(&Method::GET, "/api/terminal/l1/events"), Some(Wanted::Line("l1")));
        assert_eq!(wanted(&Method::POST, "/api/terminal/l1/calls/3"), Some(Wanted::Line("l1")));
        assert_eq!(wanted(&Method::DELETE, "/api/terminal/l1"), Some(Wanted::Line("l1")));
        assert_eq!(wanted(&Method::POST, "/api/terminal/l1/commands"), Some(Wanted::Line("l1")));
        for path in ["/api/sessions/s1", "/api/terminal", "/api/items/i1", "/api/sessions/s1/side"] {
            assert_eq!(wanted(&Method::GET, path), None, "{path}");
        }
        assert_eq!(wanted(&Method::POST, "/api/sessions/s1/side"), None);
        let found = |starts| Some(Wanted::Session { id: DISCOVERY, starts });
        assert_eq!(wanted(&Method::POST, "/api/permissions/discover"), found(true));
        assert_eq!(wanted(&Method::GET, "/api/permissions/discover"), found(false));
        assert!(crate::sessions::valid(DISCOVERY).is_err(), "no conversation is called that");
    }
}
