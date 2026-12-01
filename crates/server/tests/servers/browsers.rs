use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::place::{Asked, Place, SOON, Server, until};

async fn paired(issuer: &Server, claimer: &Server, device: &str) -> String {
    let (status, issued) = issuer.post("/api/browser/pairing", json!({})).await;
    assert_eq!(status, 200, "{issued}");
    let claim = json!({ "code": issued["code"], "deviceId": device, "name": "Trabalho" });
    let (status, claimed) = claimer.post("/api/browser/claim", claim.clone()).await;
    assert_eq!(status, 200, "a code issued on one server is claimed on another: {claimed}");
    assert_eq!(issuer.post("/api/browser/claim", claim).await.0, 403, "and only once");
    claimed["token"].as_str().expect("token").to_owned()
}

async fn stream(server: &Server, token: &str) -> impl futures_util::Stream<Item = Value> + Unpin + use<> {
    let asked = reqwest::Client::new().get(server.url("/api/browser/stream?platform=mac&version=1")).bearer_auth(token);
    let answer = asked.send().await.expect("stream");
    assert_eq!(answer.status().as_u16(), 200);
    let read = answer.bytes_stream().filter_map(|chunk| async move {
        let text = String::from_utf8_lossy(&chunk.ok()?).into_owned();
        let data = text.lines().find_map(|line| line.strip_prefix("data:"))?.trim().to_owned();
        serde_json::from_str(&data).ok()
    });
    Box::pin(read)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_browser_linked_to_one_server_is_seen_and_used_by_the_others_and_answers_through_any() {
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, Asked::default()).await, Server::start(&place, Asked::default()).await);
    let token = paired(&one, &two, "chrome-1").await;
    let mut link = stream(&one, &token).await;
    until("the other sees it", || async { two.hub.browsers().len() == 1 }).await;
    assert_eq!(two.hub.resolve("any"), browser::Resolved::Browser("chrome-1".into()));

    let hub = two.hub.clone();
    let call = tokio::task::spawn_blocking(move || {
        hub.call("chrome-1", json!({ "type": "call", "tool": "find" }), Duration::from_secs(20))
    });
    let heard = async {
        loop {
            let told = link.next().await.expect("the link is open");
            if told["tool"] == "find" {
                return told;
            }
        }
    };
    let asked = tokio::time::timeout(SOON, heard).await.expect("the call reaches the browser");
    let reply = json!({ "type": "result", "id": asked["id"], "result": { "found": 3 } }).to_string();
    let posted = reqwest::Client::new().post(two.url("/api/browser/reply")).bearer_auth(&token).body(reply);
    assert_eq!(posted.send().await.expect("posted").status().as_u16(), 204);
    assert_eq!(call.await.expect("called"), Ok(json!({ "found": 3 })));

    let watched = two.hub.watch("chrome-1", "f1", "https://x.test/grant", &["*".to_owned()]);
    assert!(watched, "a watch reaches the browser from the other server");
    let captured = json!({ "type": "captured", "flow": "f1", "status": 200, "url": "u", "body": "b" }).to_string();
    let posted = reqwest::Client::new().post(one.url("/api/browser/reply")).bearer_auth(&token).body(captured);
    assert_eq!(posted.send().await.expect("posted").status().as_u16(), 204);
    assert_eq!(two.hub.take_captured("f1").map(|found| found["status"].clone()), Some(json!(200)));
    assert_eq!(one.hub.take_captured("f1"), None, "what was captured is used once");

    let moved = stream(&two, &token).await;
    until("the first server lets it go", || async { !one.hub.linked_here("chrome-1") }).await;
    assert!(two.hub.linked_here("chrome-1"));
    assert_eq!(one.hub.browsers().len(), 1, "it is seen where it went");
    drop(moved);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_browser_is_picked_by_whoever_clicks_on_any_server_and_goes_away_with_a_dead_one() {
    let Some(place) = Place::new() else { return };
    let (mut one, two) = (Server::start(&place, Asked::default()).await, Server::start(&place, Asked::default()).await);
    let token = paired(&one, &two, "chrome-1").await;
    let mut link = stream(&one, &token).await;
    until("the other sees it", || async { two.hub.browsers().len() == 1 }).await;
    let hub = two.hub.clone();
    let pairing = tokio::task::spawn_blocking(move || hub.pair("s", Duration::from_secs(20)));
    let heard = async {
        loop {
            let told = link.next().await.expect("the link is open");
            if told["type"] == "pair" {
                return told;
            }
        }
    };
    let asked = tokio::time::timeout(SOON, heard).await.expect("asked");
    let reply = json!({ "type": "paired", "id": asked["id"], "name": "Casa" }).to_string();
    let posted = reqwest::Client::new().post(one.url("/api/browser/reply")).bearer_auth(&token).body(reply);
    assert_eq!(posted.send().await.expect("posted").status().as_u16(), 204);
    assert_eq!(pairing.await.expect("paired").map(|info| info.device_id), Ok("chrome-1".to_owned()));
    assert_eq!(two.hub.chosen("s"), Some("chrome-1".to_owned()));
    one.kill();
    let hub = two.hub.clone();
    let called = move || hub.call("chrome-1", json!({ "type": "call" }), Duration::from_secs(5));
    assert!(tokio::task::spawn_blocking(called).await.expect("called").is_err());
    until("it goes away", || async { two.hub.browsers().is_empty() }).await;
}
