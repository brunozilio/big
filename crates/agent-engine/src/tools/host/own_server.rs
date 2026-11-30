use std::time::Duration;

use serde_json::{Value, json};

use super::Reach;
use crate::model::here_http::HereHttp;
use crate::model::http::{Http, Outgoing, reason};
use crate::model::script_http::Streams;
use crate::model::CancellationToken;
use crate::tools::builtin::web::reach::{MOST_REDIRECTS, REDIRECTS};
use crate::tools::builtin::web::under;

const READ: usize = 5 << 20;
const MOST_WAIT: Duration = Duration::from_secs(15 * 60);
const HERE: std::net::Ipv4Addr = std::net::Ipv4Addr::LOCALHOST;

pub fn own(reach: &Reach<'_>, url: &str) -> Option<String> {
    let mut address = url::Url::parse(url).ok().filter(|address| address.scheme() == "http")?;
    let here = match address.host()? {
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(ip) => ip == HERE,
        url::Host::Ipv6(_) => false,
    };
    let port = address.port().filter(|_| here)?;
    super::process::lease_port(reach, port)?;
    address.set_ip_host(HERE.into()).ok()?;
    Some(address.into())
}

fn moved(from: &str, status: u16, location: Option<&str>) -> Option<String> {
    let location = location.filter(|_| REDIRECTS.contains(&status))?;
    let joined = url::Url::parse(from).ok().and_then(|base| base.join(location).ok());
    Some(joined.map_or_else(|| location.to_owned(), String::from))
}

fn kept_inside(reach: &Reach<'_>, from: &str, status: u16, location: Option<&str>) -> Result<Option<String>, String> {
    let Some(next) = moved(from, status, location) else { return Ok(None) };
    match own(reach, &next) {
        Some(next) => Ok(Some(next)),
        None => Err(format!("{from} redirects to {next}, which is not a server this plugin started; not followed")),
    }
}

async fn in_time<T>(
    reach: &Reach<'_>,
    work: impl std::future::Future<Output = Result<T, String>> + Send,
) -> Result<T, String> {
    let wait = reach.bounded(MOST_WAIT);
    tokio::time::timeout(wait, work).await.unwrap_or_else(|_| Err(format!("no answer in {}s", wait.as_secs_f64())))
}

async fn once(url: &str, headers: &[(String, String)], cancel: &CancellationToken) -> Result<Page, String> {
    let out = Outgoing { method: "GET", url, headers, body: None, streaming: false };
    let response = HereHttp.send(out, cancel).await.map_err(|error| format!("Could not fetch {url}: {}", reason(error)))?;
    let (status, location, kind) = (response.status, response.header("location"), response.header("content-type"));
    let bytes = response.body.capped(cancel, READ).await.map_err(|error| format!("Could not read {url}: {}", reason(error)))?;
    Ok(Page { status, location, kind, body: String::from_utf8_lossy(&bytes).into_owned() })
}

struct Page {
    status: u16,
    location: Option<String>,
    kind: Option<String>,
    body: String,
}

pub fn fetch(reach: &Reach<'_>, url: String, headers: &[(String, String)]) -> Result<Value, String> {
    let cancel = reach.workspace.stop.token();
    let mut url = url;
    for _ in 0..=MOST_REDIRECTS {
        let page = under(cancel, in_time(reach, once(&url, headers, cancel)))?;
        match kept_inside(reach, &url, page.status, page.location.as_deref())? {
            Some(next) => url = next,
            None => return Ok(json!({ "status": page.status, "url": url, "contentType": page.kind, "body": page.body })),
        }
    }
    Err(format!("{url} is one redirect too many: {MOST_REDIRECTS} are followed at most."))
}

pub fn scripted(reach: &Reach<'_>, streams: &Streams, name: &str, arguments: &Value) -> Result<Value, String> {
    let cancel = reach.workspace.stop.token();
    let answer = under(cancel, in_time(reach, streams.call(&HereHttp, name, arguments, cancel)))?;
    if let Some(url) = arguments.get("url").and_then(Value::as_str) {
        let status = answer["status"].as_u64().and_then(|status| u16::try_from(status).ok()).unwrap_or_default();
        kept_inside(reach, url, status, answer["headers"]["location"].as_str())?;
    }
    Ok(answer)
}

#[cfg(test)]
#[cfg(unix)]
#[path = "own_server_tests.rs"]
mod tests;
