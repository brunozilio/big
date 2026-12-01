use std::time::Duration;

use app::{ClientCommand, Envelope, RequestId, ServerEvent};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::place::{Asked, Place, SOON, Server, long, until};

async fn two(place: &Place, first: Asked) -> (Server, Server) {
    let one = Server::start(place, first).await;
    let two = Server::start(place, Asked::default()).await;
    (one, two)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_message_a_stop_and_the_screen_reach_the_server_that_answers_the_conversation() {
    let Some(place) = Place::new() else { return };
    let (one, two) = two(&place, long(60)).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    until("the answer begins", || async { one.session().await.to_string().contains("parte 1") }).await;
    one.prompted(&["comece"]).await;

    let seen = two.session().await;
    assert_eq!(seen["status"], "running");
    assert!(seen.to_string().contains("parte 0"), "what streams is seen from the other server: {seen}");

    assert_eq!(two.message("olhe também o outro").await.0, 204);
    one.steered(&["olhe também o outro"]).await;
    assert_eq!(two.prompts(), ["oi"], "the other server starts nothing");

    let (status, told) = two.post("/api/sessions/s-work/stop", json!({})).await;
    assert_eq!(status, 204, "{told}");
    until("it stopped", || async { one.session().await["status"] != "running" }).await;
    assert_ne!(two.session().await["status"], "running");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn what_another_server_streams_comes_through_the_live_feed_of_this_one() {
    let Some(place) = Place::new() else { return };
    let (one, two) = two(&place, long(60)).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    let feed = reqwest::Client::new().get(two.url("/api/live")).send().await.expect("feed");
    let mut feed = feed.bytes_stream();
    two.session().await;
    let heard = async {
        let mut text = String::new();
        while let Some(Ok(chunk)) = feed.next().await {
            text.push_str(&String::from_utf8_lossy(&chunk));
            if text.contains("\"type\":\"session\"") && text.contains("parte 8") {
                return;
            }
        }
        panic!("the feed ended: {text}");
    };
    tokio::time::timeout(SOON, heard).await.expect("the other server's words are never told here");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn two_messages_at_once_on_two_servers_start_one_answer() {
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, long(40)).await, Server::start(&place, long(40)).await);
    two.known().await;
    let before = one.prompts().len() + two.prompts().len();
    let (first, second) = tokio::join!(one.message("um"), two.message("dois"));
    assert!([first.0, second.0].contains(&204), "{first:?} {second:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let started = one.prompts().len() + two.prompts().len() - before;
    assert_eq!(started, 1, "{:?} {:?}", one.prompts(), two.prompts());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn when_the_server_that_answers_dies_the_others_say_so_and_then_go_on_with_the_conversation() {
    let Some(place) = Place::new() else { return };
    let (mut one, two) = two(&place, long(200)).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    one.kill();
    let refused = two.sent("/api/sessions/s-work/messages", json!({ "text": "ainda aí?" })).await;
    assert_eq!(refused.status().as_u16(), 503);
    assert!(refused.headers().contains_key("retry-after"));
    assert_eq!(two.prompts(), ["oi"], "nothing starts while the other may still be answering");
    until("it is taken over", || async { two.message("continue").await.0 == 204 }).await;
    two.prompted(&["oi", "continue"]).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_conversation_whose_place_another_server_took_stops_here() {
    let Some(place) = Place::new() else { return };
    let (one, two) = two(&place, long(200)).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    until("it runs", || async { one.session().await["status"] == "running" }).await;
    place.run("UPDATE claims SET holder = 'another', epoch = epoch + 1 WHERE name LIKE 'place:%'");
    until("the run stops", || async {
        let (_, ready) = one.get("/readyz").await;
        ready["work"]["chats"] == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn without_an_address_the_other_servers_say_they_cannot_reach_it_and_show_what_the_database_has() {
    let Some(place) = Place::new() else { return };
    let (one, two) = two(&place, Asked { reachable: false, ..long(60) }).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    let (status, told) = two.message("e agora?").await;
    assert_eq!((status, &told["error"]["code"]), (503, &json!("elsewhere")));
    assert_eq!(two.prompts(), ["oi"]);
    assert_eq!(two.session().await["id"], "s-work");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn nothing_that_only_claims_to_come_from_another_server_is_believed() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, Asked::default()).await;
    let id = one.peers.together().expect("together").id.clone();
    let client = reqwest::Client::new();
    let asked = json!({ "session": "s-work" });
    let bare = client.post(one.url("/api/peers/session")).json(&asked).send().await.expect("sent");
    assert_eq!(bare.status().as_u16(), 403);
    let forged = client
        .post(one.url("/api/peers/session"))
        .header("x-peer-from", "other")
        .header("x-peer-to", id.as_str())
        .header("x-peer-at", jiff::Timestamp::now().as_millisecond().to_string())
        .header("x-peer-nonce", "n")
        .header("x-peer-person", "")
        .header("x-peer-digest", "0".repeat(64))
        .header("x-peer-signature", "0".repeat(64))
        .json(&asked);
    assert_eq!(forged.send().await.expect("sent").status().as_u16(), 403);
    let marked = client.post(one.url("/api/peers/session")).header("x-peer-verified", "x").json(&asked);
    assert_eq!(marked.send().await.expect("sent").status().as_u16(), 403);
    let listed = client.get(one.url("/api/items")).header("x-peer-person", "e30").header("x-peer-verified", "x");
    assert_eq!(listed.send().await.expect("sent").status().as_u16(), 200, "stray marks are dropped, not believed");
    assert!(place.texts("SELECT sealed FROM sealed_secrets").iter().all(|text| !text.contains("\"key\"")));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn what_one_server_signed_for_another_is_answered_once() {
    let Some(place) = Place::new() else { return };
    let slow = Asked { lease: Duration::from_secs(400), ..long(60) };
    let (one, two) = (Server::start(&place, slow).await, Server::start(&place, Asked::default()).await);
    two.known().await;
    let (recorded, heard) = recorder(one.url("")).await;
    let to = one.peers.together().expect("together").id.clone();
    assert_eq!(one.message("comece").await.0, 204);
    let body = json!({ "address": recorded }).to_string();
    let row = store::ServerRow { id: to.clone(), holder: "moved".into(), body };
    place.run(&format!("DELETE FROM server_rows WHERE kind = 'server' AND id = '{to}'"));
    one.store.put_server_row("server", &row, 600_000).expect("row");
    let (status, told) = two.message("primeira").await;
    assert_eq!(status, 204, "{told}");
    let mut sent = heard.lock().expect("heard").clone();
    let (headers, path, body) = sent.remove(0);
    let replay = |headers: axum::http::HeaderMap, body: Vec<u8>| {
        reqwest::Client::new().post(one.url(&path)).headers(headers).body(body).send()
    };
    let again = replay(headers.clone(), body.clone()).await.expect("sent");
    assert_eq!(again.status().as_u16(), 403, "the same request twice");
    let changed = replay(headers, br#"{"text":"outra coisa"}"#.to_vec()).await.expect("sent");
    assert_eq!(changed.status().as_u16(), 403, "the same signature on another body");
}

type Recorded = std::sync::Arc<std::sync::Mutex<Vec<(axum::http::HeaderMap, String, Vec<u8>)>>>;

async fn recorder(to: String) -> (String, Recorded) {
    let heard = Recorded::default();
    let keeping = std::sync::Arc::clone(&heard);
    let passed = move |request: axum::extract::Request| {
        let (to, keeping) = (to.clone(), std::sync::Arc::clone(&keeping));
        async move {
            let (parts, body) = request.into_parts();
            let bytes = axum::body::to_bytes(body, usize::MAX).await.expect("body").to_vec();
            let mut headers = parts.headers.clone();
            headers.remove("host");
            headers.remove("content-length");
            let path = parts.uri.path().to_owned();
            keeping.lock().expect("heard").push((headers.clone(), path.clone(), bytes.clone()));
            let sent = reqwest::Client::new().post(format!("{to}{path}")).headers(headers).body(bytes).send();
            let answer = sent.await.expect("passed on");
            axum::http::StatusCode::from_u16(answer.status().as_u16()).expect("status")
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("address"));
    let router = axum::Router::new().fallback(passed);
    tokio::spawn(async move { axum::serve(listener, router).await });
    (address, heard)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_terminal_follows_and_commands_its_line_from_any_server_and_only_with_that_server_s_own_token() {
    let Some(place) = Place::new() else { return };
    let (one, two) = two(&place, Asked::default()).await;
    let client = reqwest::Client::new();
    let _ = one.post("/api/terminal", json!({ "folder": "/" })).await;
    let _ = two.post("/api/terminal", json!({ "folder": "/" })).await;
    let folder = one.dir.path().join("repo").to_string_lossy().into_owned();
    let opened = client.post(one.url("/api/terminal")).bearer_auth(one.bearer()).json(&json!({ "folder": folder }));
    let opened: Value = opened.send().await.expect("opened").json().await.expect("json");
    let id = opened["id"].as_str().expect("id").to_owned();
    let events = format!("/api/terminal/{id}/events");
    let refused = client.get(two.url(&events)).bearer_auth(one.bearer()).send().await.expect("asked");
    assert_eq!(refused.status().as_u16(), 401);
    let followed = client.get(two.url(&events)).bearer_auth(two.bearer()).send().await.expect("asked");
    assert_eq!(followed.status().as_u16(), 200);
    let mut followed = followed.bytes_stream();
    let command = Envelope { id: RequestId(7), payload: ClientCommand::ListModels };
    let commands = client.post(two.url(&format!("/api/terminal/{id}/commands"))).bearer_auth(two.bearer());
    assert_eq!(commands.json(&command).send().await.expect("sent").status().as_u16(), 202);
    let answered = async {
        let mut text = String::new();
        while let Some(Ok(chunk)) = followed.next().await {
            text.push_str(&String::from_utf8_lossy(&chunk));
            let mut told = text.lines().filter_map(|line| line.strip_prefix("data:"));
            if told.any(|data| matches!(serde_json::from_str(data.trim()), Ok(ServerEvent::Reply { id: RequestId(7), .. }))) {
                return;
            }
        }
        panic!("the line ended: {text}");
    };
    tokio::time::timeout(SOON, answered).await.expect("answered");
    let closed = client.delete(two.url(&format!("/api/terminal/{id}"))).bearer_auth(two.bearer()).send();
    assert_eq!(closed.await.expect("closed").status().as_u16(), 204);
    tokio::time::sleep(Duration::from_millis(200)).await;
    until("the line is gone", || async {
        let asked = client.get(two.url(&events)).bearer_auth(two.bearer()).send().await.expect("asked");
        asked.status().as_u16() == 404
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_message_no_agent_heard_wakes_its_conversation_once_on_a_server_that_is_up() {
    let Some(place) = Place::new() else { return };
    let (mut one, two) = two(&place, long(200)).await;
    let three = Server::start(&place, Asked::default()).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    until("it runs", || async { one.session().await["status"] == "running" }).await;
    place.run("INSERT INTO session_said (id, session, seq, text, at) VALUES ('m1', 's-work', 1, 'ainda a tempo?', 9999999999999)");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(two.prompts().len() + three.prompts().len(), 1, "nobody takes it while its agent works");
    one.kill();
    let woken = || async { two.prompts().len() + three.prompts().len() == 2 };
    until("a server that is up goes on with it", woken).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(woken().await, "{:?} {:?}", two.prompts(), three.prompts());
    let asked: Vec<domain::PromptRequest> = [&two, &three].iter().flat_map(|server| server.engine.requests()).collect();
    let told = asked.iter().find(|asked| asked.prompt.text.contains("message=\"m1\"")).expect("told");
    assert_eq!(told.prompt.shown.as_ref().map(|shown| shown.text.as_str()), Some("ainda a tempo?"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_message_left_when_the_person_stops_the_conversation_waits_for_the_next_one() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, long(60)).await;
    one.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    until("it runs", || async { one.session().await["status"] == "running" }).await;
    place.run("INSERT INTO session_said (id, session, seq, text, at) VALUES ('m1', 's-work', 1, 'depois', 9999999999999)");
    assert_eq!(one.post("/api/sessions/s-work/stop", json!({})).await.0, 204);
    until("it stopped", || async { one.session().await["status"] != "running" }).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(one.prompts(), ["oi", "comece"]);
    assert_eq!(place.texts("SELECT text FROM session_said"), ["depois"], "and nothing is lost");
}
