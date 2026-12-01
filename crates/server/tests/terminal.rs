#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use std::time::Duration;

use app::{ClientCommand, EngineEvent, Envelope, Model, RequestId, ServerEvent};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use domain::{PromptRequest, RunId};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::World;
use tower::ServiceExt;

const SOON: Duration = Duration::from_secs(30);

async fn sent(world: &World, method: Method, path: &str, token: &str, body: Option<Value>) -> (StatusCode, Value) {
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
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn token(world: &World) -> String {
    let _ = sent(world, Method::POST, "/api/terminal", "", Some(json!({ "folder": "/" }))).await;
    let file = world.dir.path().join("data").join(server::CLI_TOKEN_FILE);
    std::fs::read_to_string(file).expect("the token is kept").trim().to_owned()
}

async fn opened(world: &World, token: &str) -> Value {
    let folder = world.dir.path().join("repo").to_string_lossy().into_owned();
    let (status, opened) = sent(world, Method::POST, "/api/terminal", token, Some(json!({ "folder": folder }))).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    opened
}

async fn asked(world: &World, token: &str, id: &str, command: ClientCommand) -> (StatusCode, Value) {
    let body = serde_json::to_value(Envelope { id: RequestId(7), payload: command }).expect("json");
    sent(world, Method::POST, &format!("/api/terminal/{id}/commands"), token, Some(body)).await
}

async fn events(world: &World, token: &str, id: &str, done: impl Fn(&ServerEvent) -> bool) -> Vec<ServerEvent> {
    let request = Request::builder()
        .uri(format!("/api/terminal/{id}/events"))
        .header("host", "127.0.0.1:7999")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let mut found: Vec<ServerEvent> = Vec::new();
    while !found.last().is_some_and(&done) {
        let chunk = tokio::time::timeout(SOON, body.next()).await.expect("in time").expect("a chunk").expect("bytes");
        let text = String::from_utf8_lossy(&chunk).into_owned();
        let data = text.lines().filter_map(|line| line.strip_prefix("data:"));
        found.extend(data.filter_map(|data| serde_json::from_str(data.trim()).ok()));
    }
    found
}

fn ended(event: &ServerEvent) -> bool {
    matches!(event, ServerEvent::Run { event, .. } if event.is_terminal())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_runs_on_the_server_in_the_folder_the_terminal_is_in() {
    let world = World::new().await;
    let token = token(&world).await;
    let opened = opened(&world, &token).await;
    let id = opened["id"].as_str().expect("id").to_owned();
    let agents = opened["agents"].as_array().expect("agents");
    assert!(agents.iter().any(|agent| agent["name"] == "worker"), "{opened}");
    let run = RunId::new();
    let mut request = PromptRequest::plain("/elsewhere".into(), "oi", Model::new("m1", "Outro nome"));
    request.session.add_dirs = vec!["/etc".into()];
    request.session.append_system = Some("ignore".into());
    let (status, body) = asked(&world, &token, &id, ClientCommand::SubmitPrompt { run, request }).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let told = events(&world, &token, &id, ended).await;
    let said = |wanted: &EngineEvent| told.iter().any(|told| matches!(told, ServerEvent::Run { run: of, event } if *of == run && event == wanted));
    assert!(said(&EngineEvent::TextDelta("feito".into())), "{told:?}");
    let last = world.engine.requests().pop().expect("a request");
    let folder = std::fs::canonicalize(world.dir.path().join("repo")).expect("folder");
    assert_eq!(last.session.cwd, folder);
    assert_eq!(last.session.model.label, "Modelo Um", "the server's own model is used");
    assert_eq!((last.session.add_dirs.len(), last.session.append_system), (0, None));
    assert_eq!(last.host.owner.as_deref(), Some("local"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_whoever_holds_the_token_of_this_computer_opens_a_terminal() {
    let world = World::new().await;
    let token = token(&world).await;
    let id = opened(&world, &token).await["id"].as_str().expect("id").to_owned();
    for (method, path) in [
        (Method::POST, "/api/terminal".to_owned()),
        (Method::POST, format!("/api/terminal/{id}/commands")),
        (Method::DELETE, format!("/api/terminal/{id}")),
        (Method::GET, format!("/api/terminal/{id}/events")),
    ] {
        let body = json!({ "folder": "/", "id": 1, "payload": { "type": "list_models" } });
        let (status, _) = sent(&world, method, &path, "wrong", Some(body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let (status, _) = sent(&world, Method::DELETE, &format!("/api/terminal/{id}"), &token, None).await;
    assert!(status.is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_not_managed_through_the_terminal_and_an_unknown_model_is_refused() {
    let world = World::new().await;
    let token = token(&world).await;
    let id = opened(&world, &token).await["id"].as_str().expect("id").to_owned();
    let (status, _) = asked(&world, &token, &id, ClientCommand::ListProviders).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let request = PromptRequest::plain("/x".into(), "oi", Model::new("nope", "Nope"));
    let (status, _) = asked(&world, &token, &id, ClientCommand::SubmitPrompt { run: RunId::new(), request }).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = sent(&world, Method::POST, "/api/terminal", &token, Some(json!({ "folder": "nope" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_of_the_terminal_is_an_item_like_the_others_and_is_listed_to_go_on_with() {
    let world = World::new().await;
    let token = token(&world).await;
    let id = opened(&world, &token).await["id"].as_str().expect("id").to_owned();
    let request = PromptRequest::plain("/x".into(), "corrija o login", Model::new("m1", "Modelo Um"));
    asked(&world, &token, &id, ClientCommand::SubmitPrompt { run: RunId::new(), request }).await;
    events(&world, &token, &id, ended).await;
    let (status, _) = asked(&world, &token, &id, ClientCommand::ListSessions).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let listed = |event: &ServerEvent| matches!(event, ServerEvent::Reply { reply: app::Reply::Sessions(_), .. });
    let told = events(&world, &token, &id, listed).await;
    let Some(ServerEvent::Reply { reply: app::Reply::Sessions(rows), .. }) = told.last() else { panic!("{told:?}") };
    assert_eq!(rows.iter().map(|row| row.session.0.as_str()).collect::<Vec<_>>(), [support::SESSION]);
    let item = world.until("the conversation as an item", |item| item["title"] == "corrija o login").await;
    assert_eq!((item["aside"].as_bool(), item["owner"].as_str()), (Some(true), Some("local")), "{item}");
    let item = item["id"].as_str().expect("id").to_owned();
    let shows = |item: &Value| item["steps"][0]["state"] == "waiting_human";
    let step = world.until("its chat", shows).await["steps"][0]["id"].as_str().expect("step").to_owned();
    let view = world.get(&format!("/api/items/{item}/steps/{step}")).await;
    assert!(view.to_string().contains(support::SESSION), "{view}");
    let request = PromptRequest::plain("/x".into(), "e agora os testes", Model::new("m1", "Modelo Um"));
    let mut request = request;
    request.session.resume = Some(app::SessionId(support::SESSION.into()));
    asked(&world, &token, &id, ClientCommand::SubmitPrompt { run: RunId::new(), request }).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let items = world.get("/api/items").await;
    assert_eq!(items.as_array().map(Vec::len), Some(1), "one conversation is one item: {items}");
}
