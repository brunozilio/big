use super::body::Body;
use super::{ModelError, http::Response};
use std::{sync::OnceLock, time::Duration};
use tokio_util::sync::CancellationToken;

pub const STREAM_TIMEOUT: Duration = Duration::from_secs(900);

struct Shared {
    client: reqwest::Client,
    web: reqwest::Client,
}

static SECURE: OnceLock<Result<Shared, String>> = OnceLock::new();
static PLAIN: OnceLock<Result<Shared, String>> = OnceLock::new();
static HERE: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
const REDIRECTS_AT_MOST: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Roots {
    Loaded,
    Skipped,
}

fn roots_for(url: &str, proxied: bool) -> Roots {
    let plain = url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"));
    if plain && !proxied { Roots::Skipped } else { Roots::Loaded }
}

fn cell(roots: Roots) -> &'static OnceLock<Result<Shared, String>> {
    match roots {
        Roots::Loaded => &SECURE,
        Roots::Skipped => &PLAIN,
    }
}

fn plain_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "http" {
            attempt.stop()
        } else if attempt.previous().len() >= REDIRECTS_AT_MOST {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    })
}

fn build(roots: Roots) -> Result<Shared, String> {
    let runtime = platform::runtime::shared().map_err(|error| error.to_string())?;
    let _entered = runtime.enter();
    let (client, web) = match roots {
        Roots::Loaded => (super::web_client::plain(), super::web_client::builder()),
        Roots::Skipped => (
            super::web_client::plain().tls_built_in_native_certs(false).redirect(plain_redirects()),
            super::web_client::builder().tls_built_in_native_certs(false),
        ),
    };
    let client = client.build().map_err(|error| described(&error))?;
    let web = web.build().map_err(|error| described(&error))?;
    Ok(Shared { client, web })
}

fn shared(roots: Roots) -> Result<&'static Shared, ModelError> {
    cell(roots).get_or_init(|| build(roots)).as_ref().map_err(|error| ModelError::Network(error.clone()))
}

fn here() -> Result<&'static reqwest::Client, ModelError> {
    let built = HERE.get_or_init(|| {
        let runtime = platform::runtime::shared().map_err(|error| error.to_string())?;
        let _entered = runtime.enter();
        reqwest::Client::builder()
            .no_proxy()
            .tls_built_in_native_certs(false)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| described(&error))
    });
    built.as_ref().map_err(|error| ModelError::Network(error.clone()))
}

async fn ready(roots: Roots, cancel: &CancellationToken) -> Result<&'static Shared, ModelError> {
    if cell(roots).get().is_none() {
        let built = tokio::task::spawn_blocking(move || shared(roots).map(|_| ()));
        tokio::select! {
            () = cancel.cancelled() => return Err(ModelError::Cancelled),
            done = built => done.map_err(|error| ModelError::Network(error.to_string()))??,
        }
    }
    shared(roots)
}

fn leaves_for_https(response: &reqwest::Response) -> bool {
    let location = response.headers().get(reqwest::header::LOCATION).and_then(|value| value.to_str().ok());
    response.status().is_redirection()
        && location
            .and_then(|location| response.url().join(location).ok())
            .is_some_and(|target| target.scheme() == "https")
}

pub(crate) fn described(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let said = next.to_string();
        if !text.contains(&said) {
            text = format!("{text}: {said}");
        }
        cause = next.source();
    }
    text
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(String, String)],
    pub body: Option<&'a str>,
    pub total: Option<Duration>,
    pub idle: Option<Duration>,
    pub one_hop: bool,
    pub here: bool,
}

impl<'a> Ask<'a> {
    pub(crate) fn new(url: &'a str, headers: &'a [(String, String)], body: Option<&'a str>) -> Self {
        let method = if body.is_some() { "POST" } else { "GET" };
        Self { method, url, headers, body, total: None, idle: None, one_hop: false, here: false }
    }
}

pub(crate) async fn fetch(ask: Ask<'_>, cancel: &CancellationToken) -> Result<Response, ModelError> {
    if cancel.is_cancelled() {
        return Err(ModelError::Cancelled);
    }
    let lease = crate::scripted::held(ask.url);
    let roots = roots_for(ask.url, super::web_client::proxied());
    let started = std::time::Instant::now();
    let first = sent(ask, roots, cancel).await;
    audited(&ask, started, &first);
    let mut response = first?;
    if roots == Roots::Skipped && !ask.one_hop && !ask.here && leaves_for_https(&response) {
        drop(response);
        response = sent(ask, Roots::Loaded, cancel).await?;
    }
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(key, value)| Some((key.as_str().to_owned(), value.to_str().ok()?.to_owned())))
        .collect();
    let body = match ask.idle {
        Some(idle) => Body::remote(response).idle(idle),
        None => Body::remote(response),
    };
    Ok(Response { status, headers, body: body.holding(lease) })
}

fn audited(ask: &Ask<'_>, started: std::time::Instant, sent: &Result<reqwest::Response, ModelError>) {
    let address = platform::address::parts(ask.url);
    let (host, path) = (address.host.as_str(), address.path.as_str());
    let duration_ms = started.elapsed().as_millis() as u64;
    match sent {
        Ok(response) => answered(ask.method, &address, response.status().as_u16(), duration_ms),
        Err(ModelError::Cancelled) => {
            tracing::event!(target: "audit", tracing::Level::DEBUG, component = "llm", http.request.method = ask.method, server.address = host, url.path = path, duration_ms, outcome = "cancelled", "http.client.request")
        }
        Err(error) => {
            tracing::event!(target: "audit", tracing::Level::WARN, component = "llm", http.request.method = ask.method, server.address = host, url.path = path, duration_ms, outcome = "failure", error.message = %error, "http.client.request")
        }
    }
}

fn answered(method: &str, address: &platform::address::Address, status: u16, duration_ms: u64) {
    let (host, path) = (address.host.as_str(), address.path.as_str());
    if status >= 400 {
        tracing::event!(target: "audit", tracing::Level::WARN, component = "llm", http.request.method = method, server.address = host, url.path = path, http.response.status_code = status, duration_ms, outcome = "failure", "http.client.request");
    } else {
        tracing::event!(target: "audit", tracing::Level::DEBUG, component = "llm", http.request.method = method, server.address = host, url.path = path, http.response.status_code = status, duration_ms, outcome = "success", "http.client.request");
    }
}

async fn sent(ask: Ask<'_>, roots: Roots, cancel: &CancellationToken) -> Result<reqwest::Response, ModelError> {
    let client = match ask.here {
        true => here()?,
        false if ask.one_hop => &ready(roots, cancel).await?.web,
        false => &ready(roots, cancel).await?.client,
    };
    let method = reqwest::Method::from_bytes(ask.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| ModelError::Network(format!("{} is not an HTTP method", ask.method)))?;
    let mut request = client.request(method, ask.url);
    if let Some(body) = ask.body {
        request = request.body(body.to_owned());
        if !ask.headers.iter().any(|(key, _)| key.eq_ignore_ascii_case("content-type")) {
            request = request.header("content-type", "application/json");
        }
    }
    for (key, value) in ask.headers {
        request = request.header(key, value);
    }
    if let Some(total) = ask.total {
        request = request.timeout(total);
    }
    let sent = async {
        match ask.idle {
            Some(idle) => {
                tokio::time::timeout(idle, request.send()).await.map_err(|_| ModelError::Stalled(idle.as_secs()))
            }
            None => Ok(request.send().await),
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(ModelError::Cancelled),
        sent = sent => sent?.map_err(|error| ModelError::Network(described(&error))),
    }
}

#[cfg(test)]
#[path = "cancellable_http_tests.rs"]
mod tests;
