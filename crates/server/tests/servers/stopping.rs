use std::time::Duration;

use futures_util::StreamExt;
use serde_json::json;

use crate::place::{Asked, Place, SOON, Server, long, until};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn every_server_is_ready_at_once_and_says_nothing_but_whether_it_is_and_how_much_it_does() {
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, Asked::default()).await, Server::start(&place, Asked::default()).await);
    for server in [&one, &two] {
        assert_eq!(server.get("/livez").await, (200, json!({ "live": true })));
        let (status, ready) = server.get("/readyz").await;
        assert_eq!(status, 200, "{ready}");
        let work = json!({ "chats": 0, "answering": 0, "terminals": 0, "items": 0, "background": 0 });
        let told = json!({ "ready": true, "database": true, "storage": true, "secrets": true, "content": true, "content_behind": false, "draining": false, "work": work });
        assert_eq!(ready, told);
        assert_eq!(server.get("/api/items").await.0, 200, "no server waits for another to leave");
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    for server in [&one, &two] {
        assert_eq!(server.get("/readyz").await.0, 200, "nor is one asked to leave by another");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_server_told_to_stop_finishes_what_it_has_refuses_more_and_gives_back_what_it_held() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, long(20)).await;
    let two = Server::start(&place, Asked::default()).await;
    two.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    let feed = reqwest::Client::new().get(one.url("/api/live")).send().await.expect("feed");
    let mut feed = feed.bytes_stream();
    one.ask_to_stop();
    until("it is not ready any more", || async { one.get("/readyz").await.0 == 503 }).await;
    let (_, ready) = one.get("/readyz").await;
    assert_eq!((&ready["draining"], &ready["work"]["chats"]), (&json!(true), &json!(1)));
    assert_eq!(one.get("/livez").await.0, 200);
    let refused = one.sent("/api/items", json!({ "text": "novo" })).await;
    assert_eq!(refused.status().as_u16(), 503);
    assert!(refused.headers().contains_key("retry-after"));
    let ended = async { while feed.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(5), ended).await.expect("the feed is closed so the page goes elsewhere");
    assert_eq!(two.message("mais uma coisa").await.0, 204, "what it still answers is reached");
    one.steered(&["mais uma coisa"]).await;
    one.stopped().await;
    assert_eq!(one.prompts(), ["comece"]);
    let live = "SELECT name FROM claims WHERE until >= FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000)";
    assert!(place.texts(live).iter().all(|name| !name.starts_with("place:")), "{:?}", place.texts(live));
    let two_id = two.peers.together().expect("together").id.clone();
    assert_eq!(place.texts("SELECT id FROM server_rows WHERE kind = 'server'"), [two_id]);
    assert_eq!(two.message("agora aqui").await.0, 204, "the conversation goes on at once elsewhere");
    two.prompted(&["oi", "agora aqui"]).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_server_that_is_stopping_starts_no_new_item_and_another_takes_it_at_once() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, long(40)).await;
    one.known().await;
    assert_eq!(one.message("comece").await.0, 204);
    one.ask_to_stop();
    until("it is stopping", || async { one.get("/readyz").await.0 == 503 }).await;
    let id = one.create("Chegou tarde");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(one.get("/readyz").await.1["work"]["items"], 0, "it adopts nothing while it leaves");
    let two = Server::start(&place, Asked::default()).await;
    until("the other runs it", || async {
        let (_, items) = two.get("/api/items").await;
        items.as_array().is_some_and(|all| all.iter().any(|item| item["id"] == id.as_str() && item["group"] == "you"))
    })
    .await;
    assert_eq!(one.prompts(), ["oi", "comece"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn work_that_does_not_end_in_time_is_stopped_and_released() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, long(10_000)).await;
    let two = Server::start(&place, Asked::default()).await;
    two.known().await;
    assert_eq!(one.message("sem fim").await.0, 204);
    one.ask_to_stop();
    let served = async { one.stopped().await };
    tokio::time::timeout(SOON * 2, served).await.expect("it stops");
    assert_eq!(two.message("continue").await.0, 204);
    two.prompted(&["oi", "continue"]).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_server_of_a_shared_database_that_keeps_its_files_on_its_own_disk_is_not_ready() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, Asked { own_disk: true, ..Asked::default() }).await;
    assert_eq!(one.get("/readyz").await.0, 503);
    assert_eq!(one.get("/livez").await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_conversation_at_rest_goes_on_elsewhere_the_moment_its_server_begins_to_stop() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, Asked::default()).await;
    let two = Server::start(&place, Asked::default()).await;
    two.known().await;
    assert_eq!(one.message("primeira").await.0, 204);
    until("it rests", || async { one.get("/readyz").await.1["work"]["chats"] == 0 }).await;
    let kept = one.store.take_claim("work/held", one.store.node(), 60_000).expect("claim");
    assert!(kept.is_some());
    one.ask_to_stop();
    until("it is stopping", || async { one.get("/readyz").await.0 == 503 }).await;
    let began = std::time::Instant::now();
    let (status, told) = two.message("agora aqui").await;
    assert_eq!(status, 204, "{told}");
    two.prompted(&["oi", "agora aqui"]).await;
    until("it rests again", || async { two.get("/readyz").await.1["work"]["chats"] == 0 }).await;
    let (status, told) = one.message("pelo que sai").await;
    assert_eq!(status, 204, "what still arrives at the one that leaves is passed on: {told}");
    two.prompted(&["oi", "agora aqui", "pelo que sai"]).await;
    assert!(began.elapsed() < Duration::from_secs(8), "{:?}", began.elapsed());
    assert_eq!(one.get("/readyz").await.1["draining"], true, "it was still stopping");
    assert_eq!(one.prompts(), ["primeira"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn an_idle_server_told_to_stop_still_answers_until_a_balancer_sees_that_it_leaves() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, Asked::default()).await;
    one.ask_to_stop();
    until("it is not ready", || async { one.get("/readyz").await.0 == 503 }).await;
    for _ in 0..6 {
        assert_eq!(one.get("/api/items").await.0, 200);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    one.stopped().await;
}
