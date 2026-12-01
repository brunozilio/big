use serde_json::{Value, json};

use crate::place::{Asked, Place, Server};

async fn servers(place: &Place) -> (Server, Server) {
    (Server::start(place, Asked::default()).await, Server::start(place, Asked::default()).await)
}

async fn polled(server: &Server, flow: &str, choice: Option<&str>) -> Value {
    let (status, told) = server.post("/api/connections/device/poll", json!({ "flow": flow, "choice": choice })).await;
    assert_eq!(status, 200, "{told}");
    told
}

async fn started(server: &Server, provider: &str) -> Value {
    let (status, started) = server.post(&format!("/api/connections/{provider}/start"), json!({})).await;
    assert_eq!(status, 200, "{started}");
    started
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_sign_in_begun_on_one_server_is_waited_for_chosen_and_kept_by_any() {
    let Some(place) = Place::new() else { return };
    let (one, two) = servers(&place).await;
    let begun = started(&one, "fake").await;
    let flow = begun["flow"].as_str().expect("flow");
    assert_eq!(polled(&two, flow, None).await["state"], "pending");
    assert_eq!(polled(&two, flow, None).await["state"], "choose");
    assert_eq!(polled(&one, flow, None).await["state"], "choose", "what one learned the other knows");
    let done = polled(&one, flow, Some("b")).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(polled(&two, flow, Some("a")).await, done, "it is finished once");
    let records = two.store.connections().expect("connections");
    let made: Vec<&str> =
        records.iter().filter(|record| record.id != "c1").map(|record| record.label.as_str()).collect();
    assert_eq!(made, ["conta-b"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_sign_in_comes_back_to_any_server_once_and_its_secrets_are_sealed() {
    let Some(place) = Place::new() else { return };
    let (one, two) = servers(&place).await;
    let begun = started(&one, "web").await;
    let flow = begun["flow"].as_str().expect("flow").to_owned();
    let kept = place.texts("SELECT body FROM server_rows WHERE kind = 'flow'");
    assert_eq!(kept.len(), 1);
    assert!(!kept[0].contains("login.test") && !kept[0].contains("verifier"), "{kept:?}");
    let state = begun["url"].as_str().and_then(|url| url.split("state=").nth(1)).expect("state").to_owned();
    assert!(place.texts("SELECT id FROM server_rows WHERE kind = 'flow-state'").iter().all(|id| !id.contains(&state)));
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().expect("client");
    let back = |server: &Server| client.get(server.url(&format!("/oauth/callback?state={state}&code=k"))).send();
    let (first, second) = tokio::join!(back(&one), back(&two));
    let mut answers = [first.expect("back").status().as_u16(), second.expect("back").status().as_u16()];
    answers.sort_unstable();
    assert_eq!(answers, [303, 404], "the answer of the sign-in is used once");
    let again = back(&one).await.expect("back");
    assert_eq!(again.status().as_u16(), 404);
    let kept = place.texts("SELECT body FROM server_rows WHERE kind = 'flow'");
    assert!(!kept[0].contains("web-token"), "{kept:?}");
    let done = polled(&one, &flow, None).await;
    assert_eq!(done["state"], "done", "{done}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn two_polls_at_once_on_two_servers_make_one_connection_and_a_lapsed_sign_in_says_so() {
    let Some(place) = Place::new() else { return };
    let (one, two) = servers(&place).await;
    let flow = started(&one, "fake").await["flow"].as_str().expect("flow").to_owned();
    polled(&one, &flow, None).await;
    polled(&two, &flow, None).await;
    assert_eq!(polled(&one, &flow, None).await["state"], "choose");
    let choose = |server| polled(server, &flow, Some("a"));
    let (first, second) = tokio::join!(choose(&one), choose(&two));
    assert!([&first, &second].iter().any(|told| told["state"] == "done"), "{first} {second}");
    let labelled = two.store.connections().expect("connections");
    assert_eq!(labelled.iter().filter(|record| record.label == "conta-a").count(), 1);
    let late = started(&one, "web").await["flow"].as_str().expect("flow").to_owned();
    place.run("UPDATE server_rows SET until = 1 WHERE kind LIKE 'flow%'");
    assert_eq!(polled(&two, &late, None).await["state"], "failed");
}
