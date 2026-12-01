#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

#[path = "servers/place.rs"]
mod place;

use futures_util::StreamExt;
use place::{Asked, Place, SOON, Server, long, until};
use serde_json::{Value, json};

fn shared() {
    server::force_auth_mode(server::AuthMode::Shared);
}

struct Person {
    cookie: String,
    owner: String,
}

fn signed_in(server: &Server, email: &str) -> Person {
    let token = format!("token-{email}");
    let hash = platform::crypto::hex(&platform::crypto::sha256(token.as_bytes()));
    let person = domain::principal::Principal {
        user: domain::principal::UserId(format!("u-{email}")),
        email: email.to_owned(),
        name: String::new(),
    };
    let now = jiff::Timestamp::now().as_second();
    let person = server.store.ensure_user(&person, now).expect("person");
    server.store.open_session(&hash, &person.user, now, now + 3_600).expect("session");
    let cookie = format!("{}_session={token}", brand::COMMAND.replace('-', "_"));
    Person { cookie, owner: person.owner().to_owned() }
}

impl Person {
    async fn post(&self, server: &Server, path: &str, body: Value) -> (u16, Value) {
        let sent = reqwest::Client::new().post(server.url(path)).header("cookie", &self.cookie).json(&body).send();
        let answer = tokio::time::timeout(SOON, sent).await.expect("in time").expect("sent");
        (answer.status().as_u16(), answer.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, server: &Server, path: &str) -> (u16, Value) {
        let asked = reqwest::Client::new().get(server.url(path)).header("cookie", &self.cookie).send();
        let answer = tokio::time::timeout(SOON, asked).await.expect("in time").expect("asked");
        (answer.status().as_u16(), answer.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_person_goes_with_the_request_and_nobody_else_reaches_the_conversation_through_another_server() {
    shared();
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, long(60)).await, Server::start(&place, Asked::default()).await);
    let (ana, bia) = (signed_in(&one, "ana@example.com"), signed_in(&one, "bia@example.com"));
    two.known().await;
    one.store.set_owner(store::ownership::SESSION, support::SESSION, &ana.owner).expect("owner");
    let messages = format!("/api/sessions/{}/messages", support::SESSION);
    assert_eq!(ana.post(&one, &messages, json!({ "text": "comece" })).await.0, 204);
    assert_eq!(ana.post(&two, &messages, json!({ "text": "e isto" })).await.0, 204);
    one.steered(&["e isto"]).await;
    assert_eq!(bia.post(&two, &messages, json!({ "text": "intrusa" })).await.0, 404);
    assert_eq!(bia.post(&two, "/api/sessions/s-work/stop", json!({})).await.0, 404);
    let unsigned = reqwest::Client::new().post(two.url(&messages)).json(&json!({ "text": "sem entrar" })).send();
    assert_eq!(unsigned.await.expect("sent").status().as_u16(), 401);
    one.steered(&["e isto"]).await;
    let (status, seen) = ana.get(&two, "/api/sessions/s-work").await;
    assert_eq!((status, &seen["status"]), (200, &json!("running")));
    assert_eq!(bia.get(&two, "/api/sessions/s-work").await.0, 404);
    let ready = reqwest::get(two.url("/readyz")).await.expect("asked");
    assert_eq!(ready.status().as_u16(), 200, "no sign-in to be ready");
    let ready: Value = ready.json().await.expect("json");
    assert_eq!(ready, json!({ "ready": true }), "and nothing else is told to just anyone");
    let forged = reqwest::Client::new().get(two.url("/readyz")).header("x-peer-verified", "x").header("cookie", "a=b");
    let forged: Value = forged.send().await.expect("asked").json().await.expect("json");
    assert_eq!(forged, json!({ "ready": true }));
    let (_, known) = ana.get(&two, "/readyz").await;
    assert_eq!((&known["work"]["chats"], &known["database"]), (&json!(0), &json!(true)));
    assert_eq!(reqwest::get(two.url("/livez")).await.expect("asked").status().as_u16(), 200);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_terminal_kept_open_through_another_server_closes_when_the_person_is_signed_out() {
    shared();
    let Some(place) = Place::new() else { return };
    let (one, two) = (Server::start(&place, Asked::default()).await, Server::start(&place, Asked::default()).await);
    let (ana, bia) = (signed_in(&one, "ana@example.com"), signed_in(&one, "bia@example.com"));
    let (status, opened) = ana.post(&one, "/api/terminal", json!({})).await;
    assert_eq!(status, 200, "{opened}");
    let events = format!("/api/terminal/{}/events", opened["id"].as_str().expect("id"));
    assert_eq!(bia.get(&two, &events).await.0, 404, "another person's line is not there");
    let followed = reqwest::Client::new().get(two.url(&events)).header("cookie", &ana.cookie).send().await.expect("asked");
    assert_eq!(followed.status().as_u16(), 200);
    let mut followed = followed.bytes_stream();
    place.run("DELETE FROM auth_sessions");
    let ended = async { while followed.next().await.is_some() {} };
    tokio::time::timeout(SOON, ended).await.expect("the stream ends once the sign-in is gone");
    until("nothing is left to see", || async { ana.get(&two, &events).await.0 == 401 }).await;
}
