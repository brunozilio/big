use axum::body::{Body, to_bytes};
use axum::http::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONNECTION, CONTENT_LENGTH, COOKIE, HOST, ORIGIN, TRANSFER_ENCODING, UPGRADE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, Request, StatusCode};
use axum::response::Response;
use domain::principal::Principal;
use hyper_util::rt::TokioIo;

use super::{Away, Together, away, sign};

pub const MOST_BYTES: usize = 64 * 1024 * 1024;

fn stays(name: &HeaderName) -> bool {
    [HOST, COOKIE, AUTHORIZATION, ORIGIN, ACCEPT_ENCODING, CONTENT_LENGTH, TRANSFER_ENCODING, CONNECTION].contains(name)
        || name.as_str().starts_with(sign::PREFIX)
        || hop(name)
}

fn hop(name: &HeaderName) -> bool {
    matches!(name.as_str(), "keep-alive" | "proxy-connection" | "te" | "trailer" | "proxy-authorization" | "proxy-authenticate")
}

fn returned(headers: &HeaderMap) -> impl Iterator<Item = (&HeaderName, &axum::http::HeaderValue)> {
    headers.iter().filter(|(name, _)| {
        !hop(name) && ![CONNECTION, TRANSFER_ENCODING, UPGRADE, CONTENT_LENGTH].contains(*name)
    })
}

fn path_of(parts: &Parts) -> String {
    parts.uri.path_and_query().map_or_else(|| parts.uri.path().to_owned(), |path| path.as_str().to_owned())
}

impl Together {
    pub async fn forwarded(
        &self,
        to: &str,
        person: Option<&Principal>,
        request: Request<Body>,
    ) -> Result<Response, Away> {
        let (mut parts, body) = request.into_parts();
        let path = path_of(&parts);
        let upgrade = parts.extensions.remove::<hyper::upgrade::OnUpgrade>();
        let asked = parts.headers.get(UPGRADE).cloned();
        let bytes = to_bytes(body, MOST_BYTES).await.map_err(|error| Away::Broken(error.to_string()))?;
        let sent = sign::Sent { method: &parts.method, path: &path, body: &bytes };
        let mut headers = self.headers(to, person, &sent)?;
        for (name, value) in parts.headers.iter().filter(|(name, _)| !stays(name) && *name != UPGRADE) {
            headers.append(name.clone(), value.clone());
        }
        if let Some(asked) = asked.filter(|_| upgrade.is_some()) {
            headers.insert(CONNECTION, axum::http::HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, asked);
        }
        let address = self.address_of(to)?;
        let request = self.http.request(parts.method, format!("{address}{path}")).headers(headers).body(bytes);
        let answer = request.send().await.map_err(away)?;
        match upgrade {
            Some(upgrade) if answer.status() == StatusCode::SWITCHING_PROTOCOLS => Ok(tunnelled(upgrade, answer)),
            _ => passed(answer),
        }
    }
}

fn passed(answer: reqwest::Response) -> Result<Response, Away> {
    let mut response = Response::builder().status(answer.status());
    for (name, value) in returned(answer.headers()) {
        response = response.header(name, value);
    }
    response.body(Body::from_stream(answer.bytes_stream())).map_err(|error| Away::Broken(error.to_string()))
}

fn tunnelled(upgrade: hyper::upgrade::OnUpgrade, answer: reqwest::Response) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    for (name, value) in answer.headers() {
        response.headers_mut().append(name.clone(), value.clone());
    }
    tokio::spawn(async move {
        let (Ok(mine), Ok(mut theirs)) = (upgrade.await, answer.upgrade().await) else { return };
        let mut mine = TokioIo::new(mine);
        if let Err(error) = tokio::io::copy_bidirectional(&mut mine, &mut theirs).await {
            tracing::debug!(%error, "a forwarded connection ended");
        }
    });
    response
}
