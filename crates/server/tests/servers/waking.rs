use std::time::Duration;

use domain::Effort;
use serde_json::json;
use store::{Posted, Posting, Store};

use crate::place::{Asked, Place, Server, until};
use crate::support;

fn posted(store: &Store, id: &str, session: &str) {
    let target = format!("session:{session}");
    let posting = Posting {
        id,
        sender: "login",
        sender_title: "Login",
        target: &target,
        text: "qual branch?",
        reply_to: None,
        exposure: "[]",
        by: None,
        keep: Duration::from_secs(3600),
        most: 40,
    };
    assert_eq!(store.post_message(&posting).expect("posted"), Posted::Sent);
    store.release_messages(id).expect("offered");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_wake_that_does_not_begin_spends_nothing_and_every_server_waits_to_try_it_again() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, Asked::default()).await;
    let _two = Server::start(&place, Asked::default()).await;
    posted(&one.store, "m1", "ghost");
    let tried = || place.texts("SELECT CAST(epoch AS TEXT) FROM claims WHERE name = 'wake:session:ghost'");
    until("it is tried", || async { !tried().is_empty() }).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(tried(), ["1"], "one try for both servers");
    assert_eq!(place.texts("SELECT CAST(wakes AS TEXT) FROM message_marks WHERE address = 'session:ghost'"), ["0"]);
    assert_eq!(place.texts("SELECT state FROM messages WHERE id = 'm1'"), ["sent"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_conversation_woken_on_another_server_keeps_the_effort_it_was_given() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, Asked::default()).await;
    let two = Server::start(&place, Asked::default()).await;
    two.known().await;
    let path = format!("/api/sessions/{}/messages", support::SESSION);
    assert_eq!(one.post(&path, json!({ "text": "comece", "effort": "high" })).await.0, 204);
    one.prompted(&["comece"]).await;
    until("it rests", || async { one.get("/readyz").await.1["work"]["chats"] == 0 }).await;
    one.ask_to_stop();
    one.stopped().await;
    posted(&two.store, "m1", support::SESSION);
    until("it is woken there", || async { two.prompts().len() == 2 }).await;
    let woken = two.engine.requests().into_iter().find(|asked| asked.prompt.text.contains("qual branch?"));
    assert_eq!(woken.expect("woken").session.effort, Effort::High);
    let wakes = "SELECT CAST(wakes AS TEXT) FROM message_marks WHERE address = 'session:s-work'";
    assert_eq!(place.texts(wakes), ["1"], "one that began counts");
}
