use std::time::Duration;

use reqwest::header::{CONTENT_LENGTH, HeaderMap};

use crate::storage::{Meta, Source};
use crate::{Asked, Failure, Request, Result};

const MOST_SAID: usize = 16 * 1024;
const SLOWEST: u64 = 64 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Wire {
    client: reqwest::Client,
    ranges: Vec<platform::guard::Range>,
    pub(crate) stall: Duration,
}

pub(crate) struct Replied {
    pub(crate) response: reqwest::Response,
    pub(crate) sha256_header: Option<String>,
}

pub(crate) enum Outcome {
    Done(Replied),
    Refused(u16, String, Option<Duration>),
}

impl Wire {
    pub(crate) fn new(
        network: &platform::network::Settings,
        blocked: &str,
        agent: &str,
        stall: Duration,
    ) -> Result<Wire> {
        let ranges = platform::guard::ranges_of(blocked);
        let client = platform::guard::guarded(network.applied(reqwest::Client::builder()), ranges.clone())
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(agent.to_owned())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(Failure::permanent)?;
        Ok(Wire { client, ranges, stall })
    }

    pub(crate) async fn send(&self, asked: &Asked, request: Request, source: Option<&Source>) -> Result<Outcome> {
        let url = reqwest::Url::parse(&request.url).map_err(|error| refused(&error))?;
        if platform::guard::literal_blocked(&url, &self.ranges) {
            return Err(Failure::permanent("this server does not call that address"));
        }
        let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|error| refused(&error))?;
        let mut built = self.client.request(method, url);
        for (name, value) in &request.headers {
            if !name.eq_ignore_ascii_case("host") && !name.eq_ignore_ascii_case("content-length") {
                built = built.header(name, value);
            }
        }
        if let Some(source) = source {
            built = built.header(CONTENT_LENGTH, asked.size).body(body_of(source).await?);
        }
        let allowed = self.stall + Duration::from_secs(source.map_or(0, |_| asked.size / SLOWEST));
        let sent = tokio::time::timeout(allowed, built.send()).await;
        let response = sent.map_err(|_| Failure::transient("the storage took too long"))?.map_err(|error| lost(&error))?;
        if response.status().is_success() {
            return Ok(Outcome::Done(Replied { response, sha256_header: request.sha256_header }));
        }
        let (status, wait) = (response.status().as_u16(), retry_after(response.headers()));
        let said = text_of(response, MOST_SAID, self.stall).await.unwrap_or_default();
        Ok(Outcome::Refused(status, said, wait))
    }
}

async fn body_of(source: &Source) -> Result<reqwest::Body> {
    Ok(match source {
        Source::Bytes(bytes) => reqwest::Body::from(bytes.clone()),
        Source::Spooled(spooled) => reqwest::Body::from(tokio::fs::File::open(spooled.path()).await?),
    })
}

fn refused(error: &dyn std::fmt::Display) -> Failure {
    Failure::Permanent(format!("the connector described a request that cannot be sent: {error}"))
}

pub(crate) fn lost(error: &reqwest::Error) -> Failure {
    let mut said = error.to_string();
    if let Some(url) = error.url() {
        said = said.replace(url.as_str(), url.host_str().unwrap_or("the storage"));
    }
    let mut cause = std::error::Error::source(error);
    while let Some(next) = cause {
        let told = next.to_string();
        if !said.contains(&told) {
            said = format!("{said}: {told}");
        }
        cause = next.source();
    }
    if error.is_builder() { Failure::Permanent(said) } else { Failure::Transient(said) }
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: u64 = headers.get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds.min(30)))
}

pub(crate) async fn text_of(mut response: reqwest::Response, most: usize, stall: Duration) -> Result<String> {
    let mut all = Vec::new();
    loop {
        let chunk = tokio::time::timeout(stall, response.chunk()).await;
        match chunk.map_err(|_| Failure::transient("the storage stopped answering"))?.map_err(|error| lost(&error))? {
            Some(chunk) if all.len() + chunk.len() <= most => all.extend_from_slice(&chunk),
            Some(_) => return Err(Failure::permanent("the storage answered more than expected")),
            None => return Ok(String::from_utf8_lossy(&all).into_owned()),
        }
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok()).map(str::trim).filter(|value| !value.is_empty())
}

fn total(headers: &HeaderMap) -> Option<u64> {
    let ranged = text(headers, "content-range").and_then(|range| range.rsplit_once('/')).map(|(_, total)| total);
    ranged.or_else(|| text(headers, "content-length"))?.parse().ok()
}

fn modified(headers: &HeaderMap) -> i64 {
    let parsed = text(headers, "last-modified").and_then(|text| jiff::fmt::rfc2822::parse(text).ok());
    parsed.map_or(0, |at| at.timestamp().as_millisecond())
}

pub(crate) fn meta_of(replied: &Replied) -> Result<Meta> {
    let headers = replied.response.headers();
    let size = total(headers).ok_or_else(|| Failure::permanent("the storage did not say the object's size"))?;
    let sha256 = replied.sha256_header.as_deref().and_then(|name| text(headers, name)).map(str::to_ascii_lowercase);
    Ok(Meta {
        size,
        content_type: text(headers, "content-type").unwrap_or("application/octet-stream").to_owned(),
        sha256: sha256.filter(|sha256| sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit())),
        modified: modified(headers),
    })
}
