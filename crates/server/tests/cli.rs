#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use server::Told;
use support::World;
use tower::ServiceExt;

const HELLO: &str = "import { workflow, step } from \"sdk\";\nconst only = step({ name: \"only\", async run(ctx) { const r = await ctx.exec(\"printf oi\"); return ctx.pass({ said: r.stdout }); } });\nexport default workflow({ name: \"hello\", steps: [only()] });\n";

async fn sent(world: &World, method: Method, path: &str, token: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:7999")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let collected = tokio::time::timeout(Duration::from_secs(60), response.into_body().collect()).await;
    (status, collected.expect("the body ends").expect("body").to_bytes().to_vec())
}

fn json_of(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

fn told(bytes: &[u8]) -> Vec<Told> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str(data.trim()).ok())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_runs_a_workflow_in_the_open_app_and_follows_it_to_the_end() {
    let world = World::with(&[("workflows/hello.ts", HELLO)], Vec::new()).await;
    let start = json!({ "workflow": "hello", "item": { "title": "pela linha de comando" }, "model": "Modelo Um" });
    let (refused, _) = sent(&world, Method::POST, "/api/cli/runs", "wrong", Some(start.clone())).await;
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    let file = world.dir.path().join("data").join(server::CLI_TOKEN_FILE);
    let token = std::fs::read_to_string(file).expect("the token is kept").trim().to_owned();
    let (status, body) = sent(&world, Method::POST, "/api/cli/runs", &token, Some(start)).await;
    assert_eq!(status, StatusCode::OK, "{}", json_of(&body));
    let id = json_of(&body)["item"].as_str().expect("an item").to_owned();
    let item = domain::workflow::ItemId::from(id.as_str());
    for _ in 0..600 {
        if world.handle.item(&item).ok().flatten().is_some_and(|item| item.is_ended()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (status, body) = sent(&world, Method::GET, &format!("/api/cli/runs/{id}/events"), &token, None).await;
    assert_eq!(status, StatusCode::OK);
    let told = told(&body);
    let last_item = told.iter().rev().find_map(|told| match told {
        Told::Item { item } => Some(item.clone()),
        _ => None,
    });
    let last_item = last_item.expect("snapshots of the item");
    assert_eq!(last_item.input["model"], "m1", "the model is named by its full id");
    let ended = matches!(told.last(), Some(Told::Kernel { event: server::OrchestratorEvent::ItemEnded { .. } }));
    assert!(ended && last_item.ending.is_some(), "the stream ends with the item: {told:?}");
    let (status, body) = sent(&world, Method::POST, "/api/cli/reload", &token, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_of(&body)["providers"].is_u64(), "{}", json_of(&body));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_model_or_workflow_is_refused_with_its_reason() {
    let world = World::with(&[("workflows/hello.ts", HELLO)], Vec::new()).await;
    let _ = sent(&world, Method::POST, "/api/cli/reload", "", Some(json!({}))).await;
    let file = world.dir.path().join("data").join(server::CLI_TOKEN_FILE);
    let token = std::fs::read_to_string(file).expect("token").trim().to_owned();
    let (status, body) =
        sent(&world, Method::POST, "/api/cli/runs", &token, Some(json!({ "workflow": "hello", "model": "nope" })))
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json_of(&body)["error"].as_str().is_some_and(|error| error.contains("nope")));
    let (status, _) = sent(&world, Method::POST, "/api/cli/runs", &token, Some(json!({ "workflow": "missing" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_borrows_a_provider_process_only_with_the_token_and_from_a_known_provider() {
    agent_engine::providers::install_testing();
    let world = World::with(&[("workflows/hello.ts", HELLO)], Vec::new()).await;
    let asked = || Some(json!({ "key": "server" }));
    let (status, _) = sent(&world, Method::POST, "/api/cli/processes/keyed/status", "wrong", asked()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(sent(&world, Method::GET, "/api/cli/held/1", "wrong", None).await.0, StatusCode::UNAUTHORIZED);
    let token = std::fs::read_to_string(world.dir.path().join("data").join(server::CLI_TOKEN_FILE)).expect("token");
    let token = token.trim();
    let (status, body) = sent(&world, Method::POST, "/api/cli/processes/keyed/status", token, asked()).await;
    assert_eq!((status, json_of(&body)), (StatusCode::OK, json!({ "answer": "absent" })));
    let (status, body) = sent(&world, Method::POST, "/api/cli/processes/nobody/status", token, asked()).await;
    assert!(status == StatusCode::BAD_REQUEST && json_of(&body).to_string().contains("nobody"), "{}", json_of(&body));
    let (status, _) = sent(&world, Method::GET, "/api/cli/held/1", token, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only a provider's own process is held");
}
