use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONNECTION, CONTENT_LENGTH, COOKIE, HOST, ORIGIN, TRANSFER_ENCODING, UPGRADE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, Request, StatusCode};
use axum::response::Response;
use domain::principal::Principal;
use futures_util::StreamExt;
use hyper_util::rt::TokioIo;

use super::{Away, Together, away, sign};

pub fn most_bytes() -> usize {
    let forwarded = brand::coordination::FORWARD_MOST_MB.count(1..=4095, 64) << 20;
    forwarded.max(crate::error::most_body())
}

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

#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub answer: Duration,
    pub silence: Duration,
}

fn silent() -> Away {
    Away::Broken("no answer in time".to_owned())
}

impl Bounds {
    pub fn configured() -> Bounds {
        let seconds = |text: &str, built: u64| {
            Duration::from_secs(text.trim().parse().ok().filter(|seconds| *seconds > 0).unwrap_or(built))
        };
        Bounds {
            answer: seconds(brand::coordination::FORWARD_SECONDS.get(), 900),
            silence: seconds(brand::coordination::FORWARD_SILENT_SECONDS.get(), 60),
        }
    }

    pub async fn answered(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, Away> {
        tokio::time::timeout(self.answer, request.send()).await.map_err(|_| silent())?.map_err(away)
    }

    fn passed(&self, answer: reqwest::Response) -> Result<Response, Away> {
        let mut response = Response::builder().status(answer.status());
        for (name, value) in returned(answer.headers()) {
            response = response.header(name, value);
        }
        let silence = self.silence;
        let chunks = futures_util::stream::unfold(Some(answer.bytes_stream()), move |chunks| async move {
            let mut chunks = chunks?;
            match tokio::time::timeout(silence, chunks.next()).await {
                Ok(Some(Ok(chunk))) => Some((Ok(chunk), Some(chunks))),
                Ok(Some(Err(error))) => Some((Err(std::io::Error::other(error)), None)),
                Ok(None) => None,
                Err(_) => Some((Err(std::io::ErrorKind::TimedOut.into()), None)),
            }
        });
        response.body(Body::from_stream(chunks.fuse())).map_err(|error| Away::Broken(error.to_string()))
    }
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
        let bytes = to_bytes(body, most_bytes()).await.map_err(|error| Away::Broken(error.to_string()))?;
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
        let answer = self.bounds.answered(request).await?;
        match upgrade {
            Some(upgrade) if answer.status() == StatusCode::SWITCHING_PROTOCOLS => Ok(tunnelled(upgrade, answer)),
            _ => self.bounds.passed(answer),
        }
    }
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

#[cfg(test)]
mod limit_tests {
    #[test]
    fn what_one_server_takes_from_a_person_it_can_also_pass_on() {
        assert!(super::most_bytes() >= crate::error::most_body());
    }
}
