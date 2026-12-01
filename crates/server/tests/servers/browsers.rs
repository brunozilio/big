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

async fn posted(server: &Server, token: &str, body: Value) {
    let sent = reqwest::Client::new().post(server.url("/api/browser/reply")).bearer_auth(token).body(body.to_string());
    assert_eq!(sent.send().await.expect("posted").status().as_u16(), 204);
}

type Link = std::sync::Arc<std::sync::Mutex<Vec<Value>>>;

fn heard(mut link: impl futures_util::Stream<Item = Value> + Unpin + Send + 'static) -> Link {
    let told = Link::default();
    let keeping = std::sync::Arc::clone(&told);
    tokio::spawn(async move {
        while let Some(next) = link.next().await {
            keeping.lock().expect("told").push(next);
        }
    });
    told
}

async fn until_told(link: &Link, what: &str, check: impl Fn(&Value) -> bool) -> Value {
    let found = || link.lock().expect("told").iter().find(|told| check(told)).cloned();
    until(what, || async { found().is_some() }).await;
    found().expect("found")
}

fn screen(told: &Value, asked: &str) -> bool {
    told["type"] == "watch" && told["screen"] == asked
}

async fn used(agent: &Server, through: &Server, token: &str, link: &Link) {
    use domain::mcp::McpEndpoint;
    let objects = objects::Objects::folder(agent.dir.path());
    let settings = browser::Settings::configured(agent.dir.path(), objects);
    let session = browser::Session::new(agent.hub.clone(), crate::support::SESSION, settings, Vec::new()).shown();
    let asked = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read_page", "arguments": { "tabId": 1 } } });
    let calling = tokio::task::spawn_blocking(move || session.handle(&asked));
    let call = until_told(link, "the agent uses the browser", |told| told["tool"] == "read_page").await;
    posted(through, token, json!({ "type": "result", "id": call["id"], "result": { "content": [] } })).await;
    calling.await.expect("called").expect("answered");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_screen_of_an_agent_is_watched_on_a_third_server_while_its_browser_is_on_another() {
    let Some(place) = Place::new() else { return };
    let browser = Server::start(&place, Asked::default()).await;
    let mut agent = Server::start(&place, crate::place::long(400)).await;
    let page = Server::start(&place, Asked::default()).await;
    page.known().await;
    let token = paired(&browser, &page, "chrome-1").await;
    let link = heard(stream(&browser, &token).await);
    until("the agent's server sees it", || async { agent.hub.browsers().len() == 1 }).await;
    assert_eq!(agent.message("comece").await.0, 204);
    let feed = crate::feed::Feed::of(&page, "").await;
    page.session().await;
    used(&agent, &page, &token, &link).await;
    let listed = |event: &Value| event["type"] == "session.screens" && event["screens"].as_array().is_some_and(|all| !all.is_empty());
    let told = feed.until("the page is told there is a screen", listed).await;
    let id = told["screens"][0]["id"].as_str().expect("id").to_owned();
    assert_eq!(page.session().await["screens"][0]["id"], id.as_str());

    let asked = reqwest::Client::new().get(page.url(&format!("/api/sessions/s-work/screens/{id}"))).send().await;
    let watching = asked.expect("asked");
    assert_eq!(watching.status().as_u16(), 200);
    let frames = heard(Box::pin(watching.bytes_stream().filter_map(|chunk| async move {
        let text = String::from_utf8_lossy(&chunk.ok()?).into_owned();
        serde_json::from_str(text.lines().find_map(|line| line.strip_prefix("data:"))?.trim()).ok()
    })));
    let started = until_told(&link, "it starts to show", |told| screen(told, "start")).await;
    assert_eq!(started["session"], "s-work");
    for (seq, through) in [&browser, &page, &agent].into_iter().enumerate() {
        let data = format!("quadro-{seq}");
        let frame = json!({ "type": "screen", "session": "s-work", "seq": seq, "data": data, "width": 8, "height": 6 });
        posted(through, &token, frame).await;
        until_told(&frames, "the frame arrives", |told| told["frame"]["data"] == data.as_str()).await;
        until_told(&link, "and is acknowledged", |told| screen(told, "ack") && told["seq"] == seq).await;
    }
    posted(&browser, &token, json!({ "type": "screen", "session": "s-work", "title": "Painel", "place": "x.test" })).await;
    until_told(&frames, "its title too", |told| told["title"] == "Painel").await;

    agent.kill();
    let frame = json!({ "type": "screen", "session": "s-work", "seq": 9, "data": "perdido", "width": 8, "height": 6 });
    posted(&browser, &token, frame).await;
    until_told(&link, "it stops once nobody shows it", |told| screen(told, "stop")).await;
}

fn watching(answer: reqwest::Response) -> impl futures_util::Stream<Item = Value> + Unpin + Send {
    Box::pin(answer.bytes_stream().filter_map(|chunk| async move {
        let text = String::from_utf8_lossy(&chunk.ok()?).into_owned();
        serde_json::from_str(text.lines().find_map(|line| line.strip_prefix("data:"))?.trim()).ok()
    }))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_click_on_any_server_focuses_the_tab_and_the_casting_stops_when_the_last_watcher_leaves() {
    let Some(place) = Place::new() else { return };
    let browser = Server::start(&place, Asked::default()).await;
    let agent = Server::start(&place, crate::place::long(400)).await;
    let page = Server::start(&place, Asked::default()).await;
    page.known().await;
    let token = paired(&browser, &page, "chrome-1").await;
    let link = heard(stream(&browser, &token).await);
    until("the agent's server sees it", || async { agent.hub.browsers().len() == 1 }).await;
    assert_eq!(agent.message("comece").await.0, 204);
    used(&agent, &page, &token, &link).await;
    let id = page.session().await["screens"][0]["id"].as_str().expect("id").to_owned();
    let path = format!("/api/sessions/s-work/screens/{id}");

    let focusing = {
        let (url, focus) = (page.url(&format!("{path}/focus")), reqwest::Client::new());
        tokio::spawn(async move { focus.post(url).json(&json!({})).send().await.expect("sent").status().as_u16() })
    };
    let call = until_told(&link, "the tab is asked to come forward", |told| told["tool"] == "screen_focus").await;
    assert_eq!(call["session"], "s-work");
    posted(&agent, &token, json!({ "type": "result", "id": call["id"], "result": { "content": [] } })).await;
    assert_eq!(focusing.await.expect("focused"), 204);

    let opened = reqwest::Client::new().get(page.url(&path)).send().await.expect("opened");
    let other = reqwest::Client::new().get(agent.url(&path)).send().await.expect("opened");
    until_told(&link, "it starts to show", |told| screen(told, "start")).await;
    let (first, second) = (watching(opened), watching(other));
    let frames = heard(second);
    drop(first);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!link.lock().expect("told").iter().any(|told| screen(told, "stop")), "somebody still watches");
    let client = reqwest::Client::new();
    for (round, through) in [&browser, &agent, &page].into_iter().enumerate() {
        let began = std::time::Instant::now();
        for at in 0..20 {
            let seq = round * 20 + at;
            let data = format!("quadro-{seq}");
            let frame = json!({ "type": "screen", "session": "s-work", "seq": seq, "data": data, "width": 8, "height": 6 });
            let sent = client.post(through.url("/api/browser/reply")).bearer_auth(&token).body(frame.to_string());
            assert_eq!(sent.send().await.expect("posted").status().as_u16(), 204);
        }
        assert!(began.elapsed() < Duration::from_secs(10), "20 frames are quick through any server");
    }
    until_told(&frames, "the last frame arrives", |told| told["frame"]["data"] == "quadro-59").await;
    until_told(&link, "and is acknowledged", |told| screen(told, "ack") && told["seq"] == 59).await;
    let acked = link.lock().expect("told").iter().filter(|told| screen(told, "ack")).count();
    assert_eq!(acked, 60, "every frame gives its turn back");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_casting_stops_when_whoever_watches_from_another_server_leaves() {
    let Some(place) = Place::new() else { return };
    let browser = Server::start(&place, Asked::default()).await;
    let agent = Server::start(&place, crate::place::long(400)).await;
    let page = Server::start(&place, Asked::default()).await;
    page.known().await;
    let token = paired(&browser, &page, "chrome-1").await;
    let link = heard(stream(&browser, &token).await);
    until("the agent's server sees it", || async { agent.hub.browsers().len() == 1 }).await;
    assert_eq!(agent.message("comece").await.0, 204);
    used(&agent, &page, &token, &link).await;
    let id = page.session().await["screens"][0]["id"].as_str().expect("id").to_owned();
    let opened = reqwest::Client::new().get(page.url(&format!("/api/sessions/s-work/screens/{id}"))).send().await;
    let only = watching(opened.expect("opened"));
    until_told(&link, "it starts to show", |told| screen(told, "start")).await;
    drop(only);
    until_told(&link, "it stops", |told| screen(told, "stop")).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_screen_goes_on_when_the_browser_moves_to_another_server_without_the_agent_acting() {
    let Some(place) = Place::new() else { return };
    let mut browser = Server::start(&place, Asked::default()).await;
    let agent = Server::start(&place, crate::place::long(400)).await;
    let page = Server::start(&place, Asked::default()).await;
    page.known().await;
    let token = paired(&browser, &page, "chrome-1").await;
    let link = heard(stream(&browser, &token).await);
    until("the agent's server sees it", || async { agent.hub.browsers().len() == 1 }).await;
    assert_eq!(agent.message("comece").await.0, 204);
    used(&agent, &page, &token, &link).await;
    let id = page.session().await["screens"][0]["id"].as_str().expect("id").to_owned();
    let opened = reqwest::Client::new().get(page.url(&format!("/api/sessions/s-work/screens/{id}"))).send().await;
    let frames = heard(watching(opened.expect("opened")));
    until_told(&link, "it starts to show", |told| screen(told, "start")).await;
    browser.kill();
    let moved = heard(stream(&page, &token).await);
    until_told(&moved, "it is asked to show again", |told| screen(told, "start")).await;
    let frame = json!({ "type": "screen", "session": "s-work", "seq": 1, "data": "voltou", "width": 8, "height": 6 });
    posted(&page, &token, frame).await;
    until_told(&frames, "the picture is back", |told| told["frame"]["data"] == "voltou").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_prompt_to_pick_a_browser_is_withdrawn_from_the_servers_that_lost() {
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, Asked::default()).await, Server::start(&place, Asked::default()).await);
    let agent = Server::start(&place, Asked::default()).await;
    let (first, second) = (paired(&one, &two, "chrome-1").await, paired(&one, &two, "chrome-2").await);
    let (on_one, on_two) = (heard(stream(&one, &first).await), heard(stream(&two, &second).await));
    until("both are seen", || async { agent.hub.browsers().len() == 2 }).await;
    let hub = agent.hub.clone();
    let picking = tokio::task::spawn_blocking(move || hub.pair("s", Duration::from_secs(60)));
    let asked = until_told(&on_one, "asked on one", |told| told["type"] == "pair").await;
    until_told(&on_two, "asked on two", |told| told["type"] == "pair").await;
    posted(&one, &first, json!({ "type": "paired", "id": asked["id"], "name": "Casa" })).await;
    assert_eq!(picking.await.expect("picked").map(|info| info.device_id), Ok("chrome-1".to_owned()));
    let began = std::time::Instant::now();
    until_told(&on_two, "the other prompt goes away", |told| told["type"] == "pair_ended").await;
    assert!(began.elapsed() < Duration::from_secs(10), "long before its time is over");
}
