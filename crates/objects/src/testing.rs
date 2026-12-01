use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::{Asked, Describe, Failure, Operation, Page, Remote, Request, Result};

#[derive(Debug, Clone)]
struct Held {
    bytes: Vec<u8>,
    kind: String,
    sha256: String,
}

#[derive(Debug, Default)]
struct State {
    held: BTreeMap<String, Held>,
    refusals: Vec<u16>,
    cuts: usize,
    lost: usize,
    lies: bool,
    seen: Vec<String>,
    modified: i64,
}

#[derive(Debug, Clone)]
pub struct Place {
    url: String,
    state: Arc<Mutex<State>>,
    signed: Arc<AtomicU64>,
}

#[derive(Debug)]
struct Signed(Place);

#[async_trait]
impl Describe for Signed {
    async fn request(&self, asked: &Asked) -> Result<Request> {
        let count = self.0.signed.fetch_add(1, Ordering::SeqCst);
        let mut headers = BTreeMap::from([("x-signature".to_owned(), format!("s{count}"))]);
        let mut url = format!("{}/{}/{}", self.0.url, asked.place, encoded(&asked.key));
        let method = match asked.operation {
            Operation::Put => "PUT",
            Operation::Get => "GET",
            Operation::Head => "HEAD",
            Operation::Delete => "DELETE",
            Operation::List => "LIST",
        };
        if asked.operation == Operation::Put {
            headers.insert("content-type".into(), asked.content_type.clone());
            headers.insert("x-sha256".into(), asked.sha256.clone());
            if asked.absent {
                headers.insert("if-none-match".into(), "*".into());
            }
        }
        if let Some(span) = asked.range {
            headers.insert("range".into(), format!("bytes={}-{}", span.start, span.end));
        }
        if asked.operation == Operation::List {
            url = format!("{url}?limit={}&cursor={}", asked.limit, encoded(asked.cursor.as_deref().unwrap_or_default()));
        }
        Ok(Request { method: method.into(), url, headers, sha256_header: Some("x-sha256".into()) })
    }

    async fn listed(&self, _: &Asked, body: &str) -> Result<Page> {
        serde_json::from_str(body).map_err(Failure::permanent)
    }

    async fn failed(&self, _: &Asked, status: u16, body: &str) -> Failure {
        Failure::of_status(status, body)
    }
}

fn encoded(key: &str) -> String {
    url::form_urlencoded::byte_serialize(key.as_bytes()).collect()
}

fn decoded(key: &str) -> String {
    url::form_urlencoded::parse(format!("k={key}").as_bytes()).map(|(_, value)| value.into_owned()).collect()
}

impl Place {
    pub fn start() -> Place {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|error| panic!("{error}"));
        listener.set_nonblocking(true).unwrap_or_else(|error| panic!("{error}"));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_default();
        let place = Place { url: format!("http://127.0.0.1:{port}"), state: Arc::default(), signed: Arc::default() };
        let state = Arc::clone(&place.state);
        crate::storage::runtime().spawn(async move {
            let Ok(listener) = TcpListener::from_std(listener) else { return };
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(served(stream, Arc::clone(&state)));
            }
        });
        place
    }

    pub fn remote(&self, prefix: &str) -> Remote {
        let network = platform::network::Settings::default();
        Remote::new(Arc::new(Signed(self.clone())), "place", prefix, &network, "", "test")
            .unwrap_or_else(|error| panic!("{error}"))
            .retrying(4, Duration::from_millis(5))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn refuse(&self, statuses: &[u16]) {
        self.state().refusals = statuses.iter().rev().copied().collect();
    }

    pub fn cut_next(&self, times: usize) {
        self.state().cuts = times;
    }

    pub fn lose_next_answer(&self) {
        self.state().lost = 1;
    }

    pub fn corrupt(&self) {
        self.state().lies = true;
    }

    pub fn date_everything(&self, date: &str) {
        let at = jiff::fmt::rfc2822::parse(date).map(|at| at.timestamp().as_millisecond());
        self.state().modified = at.unwrap_or_default();
    }

    pub fn keys(&self) -> Vec<String> {
        self.state().held.keys().cloned().collect()
    }

    pub fn seen(&self) -> Vec<String> {
        self.state().seen.clone()
    }
}

struct Received {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

async fn received(stream: &mut TcpStream) -> Option<Received> {
    let mut all = Vec::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let head = loop {
        let read = stream.read(&mut buffer).await.ok().filter(|read| *read > 0)?;
        all.extend_from_slice(&buffer[..read]);
        if let Some(at) = all.windows(4).position(|four| four == b"\r\n\r\n") {
            break at;
        }
    };
    let text = String::from_utf8_lossy(&all[..head]).into_owned();
    let mut lines = text.lines();
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: BTreeMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let size: usize = headers.get("content-length").and_then(|size| size.parse().ok()).unwrap_or(0);
    let mut body = all[head + 4..].to_vec();
    while body.len() < size {
        let read = stream.read(&mut buffer).await.ok().filter(|read| *read > 0)?;
        body.extend_from_slice(&buffer[..read]);
    }
    Some(Received { method, path, headers, body })
}

async fn served(mut stream: TcpStream, state: Arc<Mutex<State>>) {
    let Some(request) = received(&mut stream).await else { return };
    let (answer, cut) = answered(&request, &state);
    let sent = if cut { &answer[..answer.len() - answer.len() / 3] } else { &answer[..] };
    let _ = stream.write_all(sent).await;
    let _ = stream.shutdown().await;
}

fn reply(status: u16, headers: &[(&str, String)], size: usize, body: &[u8]) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {status} Said\r\nconnection: close\r\ncontent-length: {size}\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let mut all = format!("{head}\r\n").into_bytes();
    all.extend_from_slice(body);
    all
}

fn answered(request: &Received, state: &Mutex<State>) -> (Vec<u8>, bool) {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let signature = request.headers.get("x-signature").cloned().unwrap_or_default();
    state.seen.push(format!("{} {} {signature}", request.method, request.path));
    if let Some(status) = state.refusals.pop() {
        return (reply(status, &[], 4, b"busy"), false);
    }
    let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
    let key = decoded(path.trim_start_matches("/place/"));
    let found = state.held.get(&key).cloned();
    match (request.method.as_str(), found) {
        ("PUT", Some(_)) if request.headers.contains_key("if-none-match") => (reply(412, &[], 0, b""), false),
        ("PUT", _) => {
            let header = |name: &str| request.headers.get(name).cloned().unwrap_or_default();
            let held = Held { bytes: request.body.clone(), kind: header("content-type"), sha256: header("x-sha256") };
            state.held.insert(key, held);
            let lost = std::mem::take(&mut state.lost) > 0;
            if lost { (reply(503, &[], 0, b""), false) } else { (reply(200, &[], 0, b""), false) }
        }
        ("LIST", _) => (listing(&state, &key, query), false),
        ("DELETE", _) => {
            state.held.remove(&key);
            (reply(204, &[], 0, b""), false)
        }
        (_, None) => (reply(404, &[], 0, b""), false),
        (method, Some(held)) => {
            let cut = method == "GET" && state.cuts > 0;
            state.cuts -= usize::from(cut);
            (object(request, &held, method == "HEAD", state.lies), cut)
        }
    }
}

fn object(request: &Received, held: &Held, head: bool, lies: bool) -> Vec<u8> {
    let sha = held.sha256.clone();
    let mut headers = vec![("content-type", held.kind.clone()), ("x-sha256", sha)];
    let mut bytes = held.bytes.clone();
    if lies && let Some(first) = bytes.first_mut() {
        *first = first.wrapping_add(1);
    }
    let span = request.headers.get("range").and_then(|range| range.strip_prefix("bytes=")).and_then(|range| {
        let (start, end) = range.split_once('-')?;
        Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?))
    });
    if head {
        return reply(200, &headers, bytes.len(), b"");
    }
    match span {
        Some((start, end)) => {
            headers.push(("content-range", format!("bytes {start}-{end}/{}", bytes.len())));
            reply(206, &headers, end + 1 - start, &bytes[start..=end])
        }
        None => reply(200, &headers, bytes.len(), &bytes),
    }
}

fn listing(state: &State, prefix: &str, query: &str) -> Vec<u8> {
    let asked: BTreeMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    let cursor = asked.get("cursor").cloned().unwrap_or_default();
    let limit: usize = asked.get("limit").and_then(|limit| limit.parse().ok()).unwrap_or(1000);
    let all: Vec<(&String, &Held)> =
        state.held.iter().filter(|(key, _)| key.starts_with(prefix) && **key > cursor).collect();
    let shown: Vec<serde_json::Value> = all
        .iter()
        .take(limit)
        .map(|(key, held)| serde_json::json!({ "key": key, "size": held.bytes.len(), "modified": state.modified }))
        .collect();
    let next = if all.len() > limit { all.get(limit - 1).map(|(key, _)| (*key).clone()) } else { None };
    let body = serde_json::json!({ "objects": shown, "cursor": next }).to_string();
    reply(200, &[], body.len(), body.as_bytes())
}
