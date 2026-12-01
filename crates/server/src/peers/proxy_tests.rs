use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use store::{ServerRow, Store};
use tokio_tungstenite::tungstenite::Message as Sent;

use super::testing::together;
use super::*;

const THERE: &str = "there";

async fn echo(upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .protocols(["echo"])
        .on_upgrade(|mut socket| async move {
            while let Some(Ok(message)) = socket.recv().await {
                let Message::Text(text) = message else { continue };
                let answer = Message::Text(format!("there: {text}").into());
                if socket.send(answer).await.is_err() {
                    return;
                }
            }
        })
        .into_response()
}

async fn slowly() -> Response {
    let parts = futures_util::stream::iter(0..3).then(|at| async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok::<_, std::io::Error>(format!("data: {at}\n\n"))
    });
    axum::body::Body::from_stream(parts).into_response()
}

async fn never() -> Response {
    tokio::time::sleep(Duration::from_secs(30)).await;
    "late".into_response()
}

async fn stalls() -> Response {
    let begun = futures_util::stream::once(async { Ok::<_, std::io::Error>("data: 0\n\n") });
    axum::body::Body::from_stream(begun.chain(futures_util::stream::pending())).into_response()
}

async fn seen(State(there): State<Arc<Together>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 1_000).await.expect("body");
    let path = parts.uri.path_and_query().map(ToString::to_string).unwrap_or_default();
    let verified = sign::verified(b"k", (&there.id, there.clock()), &there.nonces, &parts.headers, (&parts.method, &path));
    let verified = verified.and_then(|digest| if sign::holds(&digest, &bytes) { Ok(()) } else { Err("the body") });
    let carried: Vec<&str> =
        ["cookie", "authorization", "origin"].into_iter().filter(|name| parts.headers.contains_key(*name)).collect();
    let person = sign::person_in(&parts.headers).map(|person| person.email);
    let told = json!({ "path": path, "refused": verified.err(), "carried": carried, "person": person, "kept": parts.headers.get("x-kept").is_some() });
    axum::Json(told).into_response()
}

async fn passed(State(here): State<Arc<Together>>, request: Request) -> Response {
    match here.forwarded(THERE, Some(&Principal::local("ana@example.com")), request).await {
        Ok(response) => response,
        Err(away) => ApiError::from(away).into_response(),
    }
}

async fn serving(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}

async fn both(key: &[u8]) -> (SocketAddr, Arc<Store>) {
    let store = Arc::new(Store::in_memory(0).expect("store"));
    let there = Arc::new(together(THERE, &store, b"k"));
    let routes = Router::new()
        .route("/socket", get(echo))
        .route("/slow", get(slowly))
        .route("/never", get(never))
        .route("/stalls", get(stalls))
        .fallback(any(seen))
        .with_state(there);
    let address = serving(routes).await;
    let body = json!({ "address": format!("http://{address}") }).to_string();
    let row = ServerRow { id: THERE.to_owned(), holder: THERE.to_owned(), body };
    store.put_server_row(SERVER, &row, 60_000).expect("row");
    let mut here = together("here", &store, key);
    here.bounded(Duration::from_millis(500), Duration::from_millis(500));
    let here = Arc::new(here);
    (serving(Router::new().fallback(any(passed)).with_state(here)).await, store)
}

#[tokio::test]
async fn a_websocket_goes_through_to_the_other_server_and_back() {
    let (here, _store) = both(b"k").await;
    let (mut socket, answer) = tokio_tungstenite::connect_async(format!("ws://{here}/socket")).await.expect("connected");
    assert_eq!(answer.status().as_u16(), 101);
    for text in ["um", "dois"] {
        socket.send(Sent::Text(text.into())).await.expect("sent");
        let told = socket.next().await.expect("open").expect("told");
        assert_eq!(told.into_text().expect("text").as_str(), format!("there: {text}"));
    }
    socket.close(None).await.expect("closed");
}

#[tokio::test]
async fn a_stream_comes_as_it_is_told_and_credentials_stay_on_this_server() {
    let (here, _store) = both(b"k").await;
    let client = reqwest::Client::new();
    let answer = client.get(format!("http://{here}/slow")).send().await.expect("asked");
    let began = Instant::now();
    let mut chunks = answer.bytes_stream();
    chunks.next().await.expect("a chunk").expect("bytes");
    assert!(began.elapsed() < Duration::from_millis(500), "{:?}", began.elapsed());
    let asked = client
        .post(format!("http://{here}/api/x?y=1"))
        .header("cookie", "session=secret")
        .header("authorization", "Bearer secret")
        .header("origin", "https://app.example.com")
        .header("x-kept", "1")
        .body("body");
    let told: Value = asked.send().await.expect("asked").json().await.expect("json");
    let expected = json!({ "path": "/api/x?y=1", "refused": null, "carried": [], "person": "ana@example.com", "kept": true });
    assert_eq!(told, expected);
}

#[tokio::test]
async fn another_secret_is_refused_and_a_server_that_is_gone_is_a_clear_answer_to_try_again() {
    let (here, store) = both(b"another").await;
    let client = reqwest::Client::new();
    let told: Value = client.post(format!("http://{here}/x")).send().await.expect("asked").json().await.expect("json");
    assert_eq!(told["refused"], "the signature does not match");
    let moved = |address: Value| {
        let row = ServerRow { id: THERE.to_owned(), holder: THERE.to_owned(), body: json!({ "address": address }).to_string() };
        store.put_server_row(SERVER, &row, 60_000).expect("row");
    };
    let asked = || client.post(format!("http://{here}/x")).send();
    moved(json!("http://127.0.0.1:1"));
    let refused = asked().await.expect("asked");
    assert_eq!((refused.status().as_u16(), refused.headers().contains_key("retry-after")), (503, true));
    moved(Value::Null);
    assert_eq!(asked().await.expect("asked").json::<Value>().await.expect("json")["error"]["code"], "elsewhere");
    store.remove_server_rows_of(THERE).expect("gone");
    assert_eq!(asked().await.expect("asked").json::<Value>().await.expect("json")["error"]["code"], "retry");
}

#[tokio::test]
async fn a_server_that_never_answers_or_goes_silent_halfway_does_not_hold_the_one_that_asks() {
    let (here, _store) = both(b"k").await;
    let client = reqwest::Client::new();
    let began = Instant::now();
    assert_eq!(client.get(format!("http://{here}/never")).send().await.expect("asked").status().as_u16(), 502);
    let answer = client.get(format!("http://{here}/stalls")).send().await.expect("asked");
    let chunks: Vec<_> = answer.bytes_stream().collect().await;
    assert!(chunks.first().is_some_and(Result::is_ok) && chunks.last().is_some_and(Result::is_err));
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

#[derive(Debug)]
struct Sealed(Arc<app::InMemorySecretStore>, std::sync::atomic::AtomicBool);

impl app::SecretStore for Sealed {
    fn get(&self, id: domain::SecretId) -> Result<Option<app::Secrets>, String> {
        if self.1.load(Ordering::SeqCst) { self.0.get(id) } else { Err("sealed".to_owned()) }
    }

    fn delete(&self, id: domain::SecretId) -> Result<(), String> {
        self.0.delete(id)
    }

    fn change(&self, id: domain::SecretId, change: &mut app::SecretChange<'_>) -> Result<(), String> {
        self.0.change(id, change)
    }
}

#[tokio::test]
async fn a_server_that_could_not_read_the_shared_secret_reads_it_later_and_passes_requests_again() {
    let store = Arc::new(Store::in_memory(0).expect("store"));
    let kept = Arc::new(Sealed(Arc::default(), false.into()));
    let mut here = together("here", &store, b"");
    here.keyless();
    here.seal_with(Arc::clone(&kept) as Arc<dyn app::SecretStore>);
    here.keyed();
    assert!(here.key().is_none());
    kept.1.store(true, Ordering::SeqCst);
    here.keyed();
    let key = here.key().expect("read again");
    assert_eq!(keys::read(kept.as_ref(), here.turns, here.clock()).expect("the same for all").current, key);
}

#[tokio::test]
async fn a_secret_that_turned_is_learned_from_the_first_request_signed_with_it() {
    let store = Arc::new(Store::in_memory(0).expect("store"));
    let secrets: Arc<dyn app::SecretStore> = Arc::new(app::InMemorySecretStore::default());
    let made = |id: &str| {
        let mut server = together(id, &store, b"");
        server.keyless();
        server.seal_with(Arc::clone(&secrets));
        server.keyed();
        Arc::new(server)
    };
    let (here, there) = (made("here"), made(THERE));
    let asked = (&axum::http::Method::POST, "/x");
    let signed = || {
        let key = there.key().expect("key");
        sign::signed(&key, (THERE, "here", there.clock()), None, &sign::Sent { method: asked.0, path: asked.1, body: b"" })
    };
    assert!(here.checked(&signed().expect("signed"), asked).await.is_ok());
    let before = signed().expect("signed");
    let due = keys::Turns { every_ms: Some(1), previous_ms: 600_000 };
    let turned = keys::read(secrets.as_ref(), due, there.clock() + 10).expect("turned");
    *locked(&there.keys) = Some(turned);
    let after = signed().expect("signed");
    assert_eq!(here.checked(&after, asked).await, Err(sign::STRANGE), "strangers do not make it read all the time");
    tokio::time::sleep(keys::DOUBTED_AGAIN).await;
    assert!(here.checked(&after, asked).await.is_ok());
    assert!(here.checked(&before, asked).await.is_ok(), "the previous one still counts for a while");
}

#[tokio::test]
async fn the_time_of_a_request_is_the_one_of_the_database() {
    let store = Arc::new(Store::in_memory(0).expect("store"));
    let here = together("here", &store, b"k");
    here.skew.store(300_000, Ordering::Relaxed);
    here.announce().expect("announced");
    assert!(here.skew.load(Ordering::Relaxed).abs() < 5_000);
    assert!(here.clock().abs_diff(store.clock().expect("clock")) < 5_000);
}
