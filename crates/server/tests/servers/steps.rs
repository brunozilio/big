use std::time::Duration;

use domain::{AgentAsk, AskId, AskKind, Decision, EngineEvent, SessionId};
use serde_json::{Value, json};
use server::{OrchestratorEvent, Told};

use crate::feed::{Feed, is};
use crate::live::{created, inbox};
use crate::place::{Asked, Place, SOON, Server, long, until};
use crate::support;

const ASK: &str = "ask-1";

fn asking(texts: usize) -> Asked {
    let ask = AgentAsk { id: AskId(ASK.into()), kind: AskKind::permission("Bash", "rm -rf x", false) };
    let mut script = vec![
        EngineEvent::SessionStarted(SessionId(support::SESSION.into())),
        EngineEvent::TextDelta("antes ".into()),
        EngineEvent::Asked(ask),
    ];
    script.extend((0..texts).map(|at| EngineEvent::TextDelta(format!("parte {at} "))));
    script.push(EngineEvent::Completed { duration_ms: 0, cost_usd: None });
    Asked { script, delay: Duration::from_millis(200), ..Asked::default() }
}

fn allowed() -> Value {
    json!({ "kind": "permission", "decision": "allowed" })
}

async fn heard(server: &Server) {
    until("the answer reaches the agent", || async {
        server.engine.answers() == [(AskId(ASK.into()), Decision::Allow)]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_request_of_an_agent_running_elsewhere_is_listed_and_answered_here_and_closes_everywhere() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, asking(400)).await;
    let two = Server::start(&place, Asked::default()).await;
    let id = created(&one, "Com pergunta").await;
    let there = Feed::of(&two, "").await;
    let listed = || async { inbox(&two).await.into_iter().find(|entry| entry["id"] == ASK) };
    until("it is listed there", || async { listed().await.is_some() }).await;
    let entry = listed().await.expect("listed");
    assert_eq!((&entry["kind"], &entry["item"]["id"]), (&json!("permission"), &json!(id)));
    until("the item there says it waits", || async {
        let (_, items) = two.get("/api/items").await;
        items[0]["group"] == "you"
    })
    .await;
    let answer = json!({ "ask": ASK, "response": allowed() });
    let (status, told) = two.post("/api/inbox/respond", answer.clone()).await;
    assert_eq!(status, 204, "{told}");
    heard(&one).await;
    until("it is closed on both", || async { inbox(&one).await.is_empty() && inbox(&two).await.is_empty() }).await;
    let again = one.post("/api/inbox/respond", answer).await.0;
    assert_eq!(again, 404, "an answered request is not answered twice");
    there.until("the page there saw the item", |event| is(event, "item") && event["item"]["id"] == id.as_str()).await;
    assert_eq!(one.engine.answers().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn two_servers_answer_the_same_request_at_once_and_only_one_counts() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, asking(400)).await;
    let two = Server::start(&place, Asked::default()).await;
    created(&one, "Com pergunta").await;
    for server in [&one, &two] {
        until("it is listed", || async { inbox(server).await.iter().any(|entry| entry["id"] == ASK) }).await;
    }
    let answer = json!({ "ask": ASK, "response": allowed() });
    let (first, second) =
        tokio::join!(one.post("/api/inbox/respond", answer.clone()), two.post("/api/inbox/respond", answer.clone()));
    let statuses = [first.0, second.0];
    assert!(statuses.contains(&204) && statuses.iter().all(|status| [204, 404].contains(status)), "{statuses:?}");
    heard(&one).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_request_of_a_conversation_is_answered_through_another_server() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, asking(400)).await;
    let two = Server::start(&place, Asked::default()).await;
    two.known().await;
    let feed = Feed::of(&two, "").await;
    two.session().await;
    assert_eq!(one.message("comece").await.0, 204);
    let pending = |event: &Value| is(event, "session") && event["event"]["type"] == "permission" && event["event"]["resolution"] == "pending";
    feed.until("the request is seen there", pending).await;
    let answer = json!({ "event": ASK, "response": allowed() });
    let (status, told) = two.post("/api/sessions/s-work/respond", answer).await;
    assert_eq!(status, 204, "{told}");
    heard(&one).await;
    let resolved = |event: &Value| is(event, "session") && event["event"]["type"] == "permission" && event["event"]["resolution"] != "pending";
    feed.until("and seen resolved", resolved).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_agent_of_an_item_run_by_another_server_streams_is_steered_and_falls_back_to_the_database() {
    let Some(place) = Place::new() else { return };
    let mut one = Server::start(&place, long(400)).await;
    let two = Server::start(&place, Asked::default()).await;
    let feed = Feed::of(&two, "").await;
    created(&one, "Longo").await;
    until("the conversation is there", || async { two.get("/api/sessions/s-work").await.0 == 200 }).await;
    until("what it says is seen there", || async { two.session().await.to_string().contains("parte 2") }).await;
    assert_eq!(two.session().await["status"], "running");
    feed.until("and told as it goes", |event| is(event, "session") && event.to_string().contains("parte 9")).await;
    let (status, told) = two.message("e o outro caso?").await;
    assert_eq!(status, 204, "{told}");
    one.steered(&["e o outro caso?"]).await;
    assert!(two.prompts().is_empty(), "nothing starts on the other server");
    one.kill();
    until("the database's view is shown", || async {
        let (status, seen) = two.get("/api/sessions/s-work").await;
        status == 200 && seen["id"] == "s-work"
    })
    .await;
}

struct Follower {
    told: std::sync::Arc<std::sync::Mutex<Vec<Told>>>,
    reading: tokio::task::JoinHandle<()>,
}

impl Follower {
    async fn of(server: &Server, id: &str) -> Follower {
        use futures_util::StreamExt;
        let asked = reqwest::Client::new().get(server.url(&format!("/api/cli/runs/{id}/events"))).bearer_auth(server.bearer());
        let answer = asked.send().await.expect("asked");
        assert_eq!(answer.status().as_u16(), 200);
        let told = std::sync::Arc::<std::sync::Mutex<Vec<Told>>>::default();
        let keeping = std::sync::Arc::clone(&told);
        let reading = tokio::spawn(async move {
            let (mut body, mut text) = (answer.bytes_stream(), Vec::new());
            while let Some(Ok(chunk)) = body.next().await {
                text.extend_from_slice(&chunk);
                let whole = String::from_utf8_lossy(&text).into_owned();
                let read = whole.lines().filter_map(|line| serde_json::from_str(line.strip_prefix("data:")?.trim()).ok());
                *keeping.lock().expect("told") = read.collect();
            }
        });
        Follower { told, reading }
    }

    fn told(&self) -> Vec<Told> {
        self.told.lock().expect("told").clone()
    }

    fn says(&self, text: &str) -> bool {
        self.told().iter().any(|told| matches!(told, Told::Engine { event: EngineEvent::TextDelta(said), .. } if said == text))
    }

    fn kernel(&self, wanted: impl Fn(&OrchestratorEvent) -> bool) -> usize {
        self.told().iter().filter(|told| matches!(told, Told::Kernel { event } if wanted(event))).count()
    }

    async fn ends(self) -> Vec<Told> {
        let Follower { told, reading } = self;
        tokio::time::timeout(SOON, reading).await.expect("it ends").expect("read");
        told.lock().expect("told").clone()
    }
}

async fn command(server: &Server, path: &str, body: Value) -> (u16, Value) {
    let sent = reqwest::Client::new().post(server.url(path)).bearer_auth(server.bearer()).json(&body);
    let answer = tokio::time::timeout(SOON, sent.send()).await.expect("in time").expect("sent");
    (answer.status().as_u16(), answer.json().await.unwrap_or(Value::Null))
}

async fn started(server: &Server) -> String {
    let _ = command(server, "/api/cli/runs", json!({ "workflow": "default" })).await;
    let item = json!({ "title": "pela linha", "text": "pela linha" });
    let (status, told) = command(server, "/api/cli/runs", json!({ "workflow": "default", "item": item })).await;
    assert_eq!(status, 200, "{told}");
    told["item"].as_str().expect("item").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_command_line_follows_answers_and_ends_a_run_of_another_server() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, asking(30)).await;
    let two = Server::start(&place, Asked::default()).await;
    let _ = command(&two, "/api/cli/runs", json!({ "workflow": "none" })).await;
    let id = started(&one).await;
    let follower = Follower::of(&two, &id).await;
    until("the agent is heard there", || async { follower.says("parte 1 ") }).await;
    let asked = |event: &OrchestratorEvent| matches!(event, OrchestratorEvent::Asked { .. });
    until("its request too", || async { follower.kernel(asked) > 0 }).await;
    let (status, told) = command(&two, &format!("/api/cli/asks/{ASK}"), json!("Allow")).await;
    assert_eq!(status, 204, "{told}");
    heard(&one).await;
    until("it waits for a person", || async {
        follower.told().iter().any(|told| matches!(told, Told::Item { item } if item.waiting_human()))
    })
    .await;
    let begun = |event: &OrchestratorEvent| matches!(event, OrchestratorEvent::Session { .. });
    assert_eq!(follower.kernel(begun), 1, "the session of the step is told once");
    let (status, told) = command(&two, &format!("/api/cli/runs/{id}/steps/approve"), json!({ "action": "approve" })).await;
    assert_eq!(status, 204, "{told}");
    let told = follower.ends().await;
    assert!(matches!(told.last(), Some(Told::Kernel { event: OrchestratorEvent::ItemEnded { .. } })), "{:?}", told.last());
    let parts = told.iter().filter(|told| matches!(told, Told::Engine { event: EngineEvent::TextDelta(said), .. } if said == "parte 7 "));
    assert_eq!(parts.count(), 1, "nothing the agent says is told twice");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn the_command_line_cancels_a_run_of_another_server_and_keeps_following_when_its_server_dies() {
    let Some(place) = Place::new() else { return };
    let one = Server::start(&place, long(400)).await;
    let two = Server::start(&place, Asked::default()).await;
    let _ = command(&two, "/api/cli/runs", json!({ "workflow": "none" })).await;
    let id = started(&one).await;
    let follower = Follower::of(&two, &id).await;
    until("the agent is heard there", || async { follower.says("parte 3 ") }).await;
    assert_eq!(command(&two, &format!("/api/cli/runs/{id}/cancel"), json!({})).await.0, 204);
    follower.ends().await;
    until("the agent stopped", || async { one.get("/readyz").await.1["work"]["items"] == 0 }).await;

    let mut three = Server::start(&place, Asked::default()).await;
    let _ = command(&three, "/api/cli/runs", json!({ "workflow": "none" })).await;
    let id = started(&three).await;
    let follower = Follower::of(&two, &id).await;
    let waits = |told: &Told| matches!(told, Told::Item { item } if item.waiting_human());
    until("it waits", || async { follower.told().iter().any(waits) }).await;
    three.kill();
    let (status, told) = command(&two, &format!("/api/cli/runs/{id}/steps/approve"), json!({ "action": "approve" })).await;
    assert_eq!(status, 204, "{told}");
    let told = follower.ends().await;
    assert!(matches!(told.last(), Some(Told::Kernel { event: OrchestratorEvent::ItemEnded { .. } })), "{:?}", told.last());
}
