use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};

use crate::feed::{Feed, Told, is};
use crate::place::{Asked, Place, Server, long, until};
use crate::support;

pub async fn created(server: &Server, text: &str) -> String {
    let made = json!({ "text": text, "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = server.post("/api/items", made).await;
    assert_eq!(status, 200, "{item}");
    item["id"].as_str().expect("id").to_owned()
}

pub async fn inbox(server: &Server) -> Vec<Value> {
    server.get("/api/inbox").await.1.as_array().cloned().unwrap_or_default()
}

async fn pair(place: &Place) -> (Server, Server) {
    (Server::start(place, Asked::default()).await, Server::start(place, Asked::default()).await)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn an_item_and_what_it_waits_for_are_seen_and_answered_from_any_server_as_they_happen() {
    let Some(place) = Place::new() else { return };
    let (one, two) = pair(&place).await;
    let (here, there) = (Feed::of(&one, "").await, Feed::of(&two, "").await);
    let id = created(&one, "Corrigir o login").await;
    let of = |event: &Value| is(event, "item") && event["item"]["id"] == id.as_str();
    there.until("the item is there", of).await;
    there.until("it waits for a person", |event| of(event) && event["item"]["group"] == "you").await;
    until("the request is listed there", || async { inbox(&two).await.iter().any(|entry| entry["item"]["id"] == id.as_str()) }).await;
    let path = format!("/api/items/{id}/steps/approve/input");
    let (status, told) = two.post(&path, json!({ "action": "approve", "payload": null })).await;
    assert_eq!(status, 204, "{told}");
    for feed in [&here, &there] {
        feed.until("it was delivered", |event| of(event) && event["item"]["group"] == "delivered").await;
    }
    until("nothing waits any more", || async { inbox(&one).await.is_empty() && inbox(&two).await.is_empty() }).await;

    assert_eq!(one.post(&format!("/api/items/{id}/archive"), json!({})).await.0, 204);
    for feed in [&here, &there] {
        feed.until("it was archived", |event| of(event) && !event["item"]["archivedAt"].is_null()).await;
    }
    let theme = json!({ "theme": "dark" });
    let put = reqwest::Client::new().put(one.url("/api/branding")).json(&theme).send().await.expect("put");
    assert_eq!(put.status().as_u16(), 200);
    there.until("the preference is there", |event| is(event, "branding") && event["branding"]["theme"] == "dark").await;
    let before = there.told().iter().filter(|told| is(&told.event, "connections")).count();
    let removed = reqwest::Client::new().delete(one.url("/api/connections/c1")).send().await.expect("removed");
    assert!(removed.status().is_success());
    until("the connections changed there", || async {
        there.told().iter().filter(|told| is(&told.event, "connections")).count() > before
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn after_its_server_dies_a_page_goes_on_at_another_and_is_told_to_read_everything_again() {
    let Some(place) = Place::new() else { return };
    let (mut one, two) = pair(&place).await;
    let first = Feed::of(&one, "").await;
    let id = created(&one, "Trocar o logo").await;
    first.until("it waits", |event| event["item"]["id"] == id.as_str() && event["item"]["group"] == "you").await;
    let last = first.last();
    assert!(!last.is_empty());
    one.kill();
    until("the feed ends", || async { first.ended() }).await;
    let path = format!("/api/items/{id}/steps/approve/input");
    let (status, told) = two.post(&path, json!({ "action": "approve", "payload": null })).await;
    assert_eq!(status, 204, "{told}");
    let again = Feed::of(&two, &last).await;
    until("it is told something", || async { !again.told().is_empty() }).await;
    assert_eq!(again.told()[0], Told { id: String::new(), event: json!({ "type": "resync" }) });
    let of = |event: &Value| event["item"]["id"] == id.as_str() && event["item"]["group"] == "delivered";
    again.until("the one that adopted it delivers", of).await;
    let mark = again.last();
    let same = Feed::of(&two, &mark).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(same.told().iter().all(|told| !is(&told.event, "resync")), "the same server only tells what was missed");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn when_a_server_s_ear_is_cut_its_pages_read_everything_again() {
    let Some(place) = Place::new() else { return };
    let (_one, two) = pair(&place).await;
    let feed = Feed::of(&two, "").await;
    feed.until("hello", |event| is(event, "hello")).await;
    until("told to read again", || async {
        place.run(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE query LIKE 'LISTEN%' AND query LIKE '%' || current_schema() || '%'",
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        feed.told().iter().any(|told| is(&told.event, "resync"))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_conversation_opened_through_one_server_streams_to_the_page_connected_to_another() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, long(80)).await;
    let (two, three) = pair(&place).await;
    two.known().await;
    let feed = Feed::of(&three, "").await;
    two.session().await;
    let early = Feed::of(&two, "").await;
    assert_eq!(one.message("comece").await.0, 204);
    let words = |text: &'static str| move |event: &Value| is(event, "session") && event.to_string().contains(text);
    feed.until("the first words", words("parte 1")).await;
    feed.until("it says it runs", |event| is(event, "session.status") && event["status"] == "running").await;
    feed.until("more words", words("parte 9")).await;
    early.until("also on the one that opened it", words("parte 9")).await;
    let late = Feed::of(&one, "").await;
    late.until("and on one connected later", words("parte 12")).await;
    let (status, _) = three.post("/api/sessions/s-work/stop", json!({})).await;
    assert_eq!(status, 204);
    for feed in [&feed, &early, &late] {
        until("it stopped everywhere", || async {
            let told = feed.told();
            let status = told.iter().rev().find(|told| is(&told.event, "session.status"));
            status.is_some_and(|told| told.event["status"] != "running")
        })
        .await;
    }
}

#[derive(Default)]
struct Page {
    items: BTreeMap<String, Value>,
    last: String,
}

impl Page {
    async fn reload(&mut self, server: &Server) {
        let listed = server.get("/api/items").await.1;
        for item in listed.as_array().cloned().unwrap_or_default() {
            self.items.insert(item["id"].as_str().expect("id").to_owned(), item);
        }
    }

    async fn follow(&mut self, server: &Server, for_long: Duration) {
        let feed = Feed::of(server, &self.last).await;
        tokio::time::sleep(for_long).await;
        let told = feed.told();
        let marks: Vec<u64> =
            told.iter().filter_map(|told| told.id.split_once(':')?.1.parse().ok()).collect();
        assert!(marks.windows(2).all(|pair| pair[0] < pair[1]), "nothing is told twice or out of order: {marks:?}");
        for told in &told {
            if is(&told.event, "resync") {
                self.reload(server).await;
            } else if is(&told.event, "item") {
                let id = told.event["item"]["id"].as_str().expect("id").to_owned();
                self.items.insert(id, told.event["item"].clone());
            }
        }
        if !told.is_empty() {
            self.last = feed.last();
        }
    }

    fn groups(&self) -> BTreeMap<String, String> {
        let group = |item: &Value| format!("{} {} {}", item["group"], item["current"], item["archivedAt"].is_null());
        self.items.iter().map(|(id, item)| (id.clone(), group(item))).collect()
    }
}

async fn busy(servers: &[&Server], count: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for n in 0..count {
        let id = created(servers[n % servers.len()], &format!("Item {n}")).await;
        ids.push(id);
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    for (n, id) in ids.iter().enumerate() {
        let server = servers[(n + 1) % servers.len()];
        until("it waits", || async {
            server.get("/api/inbox").await.1.as_array().is_some_and(|all| all.iter().any(|entry| entry["item"]["id"] == id.as_str()))
        })
        .await;
        let path = format!("/api/items/{id}/steps/approve/input");
        let (status, told) = server.post(&path, json!({ "action": "approve", "payload": null })).await;
        assert_eq!(status, 204, "{told}");
    }
    ids
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_page_that_keeps_moving_between_servers_under_load_ends_with_exactly_what_is_there() {
    let Some(place) = Place::new() else { return };
    let (one, two) = pair(&place).await;
    let (mut moving, mut still) = (Page::default(), Page::default());
    still.reload(&two).await;
    let standing = Feed::of(&two, "").await;
    let moved = async {
        moving.reload(&one).await;
        for turn in 0..40 {
            let server = if turn % 2 == 0 { &one } else { &two };
            moving.follow(server, Duration::from_millis(100 + 37 * (turn % 5))).await;
        }
    };
    let servers = [&one, &two];
    let (ids, ()) = tokio::join!(busy(&servers, 24), moved);
    until("all is delivered", || async {
        let listed = two.get("/api/items").await.1;
        listed.as_array().is_some_and(|all| all.len() == ids.len() && all.iter().all(|item| item["group"] == "delivered"))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    moving.follow(&one, Duration::from_millis(500)).await;
    moving.follow(&two, Duration::from_millis(500)).await;
    let before_any = standing.told().iter().position(|told| is(&told.event, "item")).unwrap_or_default();
    for (at, told) in standing.told().into_iter().enumerate() {
        assert!(!is(&told.event, "resync") || at < before_any, "a page that stayed was told everything as it happened");
        if is(&told.event, "item") {
            still.items.insert(told.event["item"]["id"].as_str().expect("id").to_owned(), told.event["item"].clone());
        }
    }
    let mut truth = Page::default();
    truth.reload(&one).await;
    assert_eq!(still.groups(), truth.groups());
    assert_eq!(moving.groups(), truth.groups());
    let repeated = standing.told().windows(2).filter(|pair| is(&pair[0].event, "item") && pair[0].event == pair[1].event).count();
    assert_eq!(repeated, 0, "the same state is never told twice in a row");
    assert_eq!(one.prompts().len() + two.prompts().len(), ids.len(), "each ran once");
    assert_eq!(support::SESSION, "s-work");
}
