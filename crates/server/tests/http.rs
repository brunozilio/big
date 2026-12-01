#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::{SESSION, World, fixture};
use tower::ServiceExt;

fn keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().map(|fields| fields.keys().cloned().collect()).unwrap_or_default();
    keys.sort();
    keys
}

const ITEM_KEYS: [&str; 33] = [
    "accepting",
    "activity",
    "application",
    "aside",
    "archivedAt",
    "attention",
    "createdAt",
    "current",
    "delivered",
    "doneAt",
    "git",
    "group",
    "groups",
    "id",
    "impediment",
    "joinable",
    "links",
    "creator",
    "live",
    "origin",
    "output",
    "owner",
    "recap",
    "references",
    "running",
    "sources",
    "status",
    "steps",
    "title",
    "trail",
    "untitled",
    "updatedAt",
    "workflow",
];

fn item_keys() -> Vec<String> {
    let mut wanted: Vec<String> = ITEM_KEYS.iter().map(|key| (*key).to_owned()).collect();
    wanted.dedup();
    wanted.sort();
    wanted
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_runs_waits_for_the_human_and_is_delivered() {
    let world = World::new().await;
    let created = world
        .send(
            Method::POST,
            "/api/items",
            Some(json!({
                "text": "Corrigir o login\nDetalhes", "issue": null, "model": "auto", "attachments": [],
            })),
        )
        .await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.1);
    let item = created.1;
    assert_eq!(keys(&item), item_keys());
    assert_eq!(item["title"], "Corrigir o login");
    assert_eq!(item["steps"][0]["label"], "Trabalho");
    let id = item["id"].as_str().expect("id").to_owned();

    let waiting = world.until("waiting", |item| item["group"] == "you").await;
    assert_eq!(waiting["attention"]["action"]["step"], "approve");
    assert_eq!(waiting["steps"][1]["state"], "waiting_human");
    assert_eq!(waiting["steps"][1]["logo"], "<svg/>");
    assert!(waiting["steps"][1]["requires"].is_string(), "{waiting}");
    assert!(waiting["steps"][1]["provider"].is_string(), "{waiting}");
    assert_ne!(waiting["updatedAt"], item["updatedAt"]);
    fixture("item", &waiting);
    fixture("items", &world.get("/api/items").await);

    let work = world.get(&format!("/api/items/{id}/steps/work")).await;
    assert_eq!(work["blocks"], json!([{ "type": "chat", "session": SESSION, "composer": true }]));
    assert_eq!(work["attempts"][0]["state"], "passed");
    fixture("step", &work);
    let approve = world.get(&format!("/api/items/{id}/steps/approve")).await;
    assert_eq!(
        approve["blocks"][1],
        json!({ "type": "actions", "buttons": [{ "action": "approve", "label": "approve" }] })
    );
    fixture("step-waiting", &approve);

    let wrong =
        world.send(Method::POST, &format!("/api/items/{id}/steps/work/input"), Some(json!({ "payload": {} }))).await;
    assert_eq!(wrong.0, StatusCode::BAD_REQUEST);
    let answered = world
        .send(
            Method::POST,
            &format!("/api/items/{id}/steps/approve/input"),
            Some(json!({ "action": "approve", "payload": null })),
        )
        .await;
    assert_eq!(answered.0, StatusCode::NO_CONTENT, "{}", answered.1);

    let delivered = world.until("delivered", |item| item["group"] == "delivered").await;
    assert!(delivered["doneAt"].is_string());
    assert_eq!(delivered["references"][0]["url"], "https://desk.test/K-1", "the reference the step reported");
    assert_eq!(delivered["references"][0]["name"], "Fake");
    assert_eq!(delivered["output"]["key"], "o/r#3");
    assert_eq!(delivered["output"]["connection"], "c1");
    assert!(world.provider.calls.lock().expect("calls").iter().any(|(action, _)| action == "desk.issue"));

    let rerun = world.send(Method::POST, &format!("/api/items/{id}/rerun"), Some(json!({ "step": "approve" }))).await;
    assert_eq!(rerun.0, StatusCode::NO_CONTENT, "{}", rerun.1);
    world.until("waiting again", |item| item["group"] == "you").await;
    let cancelled = world.send(Method::POST, &format!("/api/items/{id}/cancel"), Some(json!({}))).await;
    assert_eq!(cancelled.0, StatusCode::NO_CONTENT);
    world.until("cancelled", |item| item["group"] == "delivered").await;
    let missing = world.send(Method::POST, "/api/items/nope/cancel", Some(json!({}))).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(missing.1["error"]["code"], "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_item_needs_a_text_or_an_issue_and_keeps_the_issue_and_model() {
    let world = World::new().await;
    let empty = world
        .send(
            Method::POST,
            "/api/items",
            Some(json!({ "text": " ", "issue": null, "model": "auto", "attachments": [] })),
        )
        .await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    for wrong in [json!({ "effort": "enorme" }), json!({ "effort": 3 })] {
        let mut body = json!({ "text": "x", "model": "m1", "attachments": [] });
        body.as_object_mut().expect("object").extend(wrong.as_object().expect("object").clone());
        assert_eq!(world.send(Method::POST, "/api/items", Some(body)).await.0, StatusCode::BAD_REQUEST);
    }
    let body = json!({
        "text": "", "sources": [{ "kind": "issue", "connection": "c1", "subject": "K-1" }], "model": "m1",
        "effort": "high", "attachments": [],
    });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["title"], "K-1");
    assert_eq!(item["origin"]["key"], "K-1");
    assert_eq!(item["origin"]["connection"], "c1");
    assert_eq!(item["origin"]["name"], "Fake");
    assert_eq!(item["sources"][0]["kind"], "issue");
    assert_eq!(item["sources"][0]["key"], "K-1");
    assert_eq!(item["sources"][0]["connection"], "c1");
    world.until("the agent ran", |item| item["group"] == "you").await;
    let asked = world.engine.requests();
    assert!(asked.iter().any(|request| request.session.model.id == "m1"), "the item's model went to the agent");
    assert!(asked.iter().any(|request| request.session.effort == domain::Effort::High), "and its effort");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_shows_its_events_and_refuses_unknown_answers() {
    let world = World::new().await;
    world
        .send(
            Method::POST,
            "/api/items",
            Some(json!({ "text": "x", "issue": null, "model": "auto", "attachments": [] })),
        )
        .await;
    world.until("the agent ran", |item| item["group"] == "you").await;
    let session = world.get(&format!("/api/sessions/{SESSION}")).await;
    assert_eq!(keys(&session), ["agents", "events", "id", "mode", "model", "screens", "status", "suggestion", "title", "work"]);
    assert_eq!(session["status"], "idle");
    fixture("session", &session);
    assert_eq!(world.get(&format!("/api/sessions/{SESSION}")).await, session, "an unchanged session reads the same");
    let bad = world.send(Method::GET, "/api/sessions/..", None).await;
    assert_ne!(bad.0, StatusCode::OK);
    let unknown = world
        .send(
            Method::POST,
            &format!("/api/sessions/{SESSION}/respond"),
            Some(json!({
                "event": "nope", "response": { "kind": "permission", "decision": "allowed" },
            })),
        )
        .await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let stop = world.send(Method::POST, &format!("/api/sessions/{SESSION}/stop"), Some(json!({}))).await;
    assert_eq!(stop.0, StatusCode::CONFLICT);
    let mut feed = world.ctx_live.subscribe();
    let sent = world
        .send(
            Method::POST,
            &format!("/api/sessions/{SESSION}/messages"),
            Some(json!({ "text": "continue", "model": null, "attachments": [] })),
        )
        .await;
    assert_eq!(sent.0, StatusCode::NO_CONTENT, "{}", sent.1);
    let resumed = |request: &domain::PromptRequest| request.prompt.text == "continue";
    for _ in 0..200 {
        if world.engine.requests().iter().any(resumed) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let requests = world.engine.requests();
    let continued = requests.iter().find(|request| resumed(request)).expect("the message reached the agent");
    let first = requests.iter().find_map(|request| request.session.agent.as_ref()).map(|agent| agent.name.clone());
    assert!(first.is_some(), "the step ran a named agent");
    assert_eq!(
        continued.session.agent.as_ref().map(|agent| agent.name.clone()),
        first,
        "the chat goes on as the agent that ran the step, with its tools and mode"
    );
    let mut suggested = Value::Null;
    for _ in 0..200 {
        suggested = world.get(&format!("/api/sessions/{SESSION}")).await["suggestion"].clone();
        if !suggested.is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(suggested, "rode os testes", "a finished reply leaves a suggestion for what to say next");
    let mut announced = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while announced.is_none() && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(text)) = tokio::time::timeout(Duration::from_millis(200), feed.recv()).await {
            let event: Value = serde_json::from_str(&text.data).expect("json");
            if event["type"] == "session.suggestion" && !event["suggestion"].is_null() {
                announced = Some(event);
            }
        }
    }
    let announced = announced.expect("the suggestion is announced on the live feed");
    assert_eq!(announced["suggestion"], "rode os testes");
    fixture("live-session-suggestion", &announced);
    let side = world
        .send(Method::POST, &format!("/api/sessions/{SESSION}/side"), Some(json!({ "text": "em que passo está?" })))
        .await;
    assert_eq!(side.0, StatusCode::OK, "{}", side.1);
    assert_eq!(side.1["answer"], "está no passo dois");
    let asked_aside =
        world.engine.requests().into_iter().rfind(|r| r.session.command == Some(domain::SessionCommand::Side));
    let asked_aside = asked_aside.expect("the side question went to the agent's session");
    assert_eq!(asked_aside.session.resume.as_ref().map(|s| s.0.as_str()), Some(SESSION));
    let empty = world.send(Method::POST, &format!("/api/sessions/{SESSION}/side"), Some(json!({ "text": " " }))).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    let missing = world.send(Method::GET, "/api/sessions/nao-existe", None).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_list_sign_in_with_a_device_choose_an_account_and_disconnect() {
    let world = World::new().await;
    let listed = world.get("/api/connections").await;
    assert_eq!(listed["providers"][0]["key"], "fake");
    assert_eq!(listed["providers"][0]["signIn"], "device");
    assert_eq!(listed["providers"][0]["group"], "desk");
    assert_eq!(
        listed["connections"][0],
        json!({
            "id": "c1", "provider": "fake", "label": "Fake", "account": "eu",
            "capabilities": ["desk", "code", "belts"], "status": "ok",
        })
    );
    let bindings = &listed["providers"][1]["bindings"];
    assert_eq!((&bindings[0]["section"], &bindings[0]["order"]), (&json!("Planejamento"), &json!(10)));
    assert_eq!((&bindings[1]["section"], &bindings[1]["order"]), (&json!("Planejamento"), &json!(10.5)));
    assert_eq!(
        bindings[2],
        json!({ "capability": "plain", "scope": "repository", "label": "Sem seção", "multiple": false })
    );
    let kinds: Vec<&str> =
        listed["repositoryKinds"].as_array().into_iter().flatten().filter_map(|kind| kind["key"].as_str()).collect();
    assert_eq!(kinds, ["folder"], "the platform only knows a folder; a package brings its own kinds");
    assert_eq!(listed["repositoryKinds"][0], json!({ "key": "folder", "label": "Pasta", "describe": "a folder the agent works in directly", "workspace": "folder" }));
    assert_eq!(listed["repositoryFields"], json!([]));
    fixture("connections", &listed);
    let (status, started) =
        world.send(Method::POST, "/api/connections/fake/start", Some(json!({ "fields": {} }))).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!((started["kind"].as_str(), started["code"].as_str()), (Some("device"), Some("ABCD-EFGH")));
    let flow = started["flow"].clone();
    let pending = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    assert_eq!(pending, json!({ "state": "pending" }));
    let choose = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    assert_eq!(choose["state"], "choose", "{choose}");
    assert_eq!(choose["choices"][1]["detail"], "b.test");
    let done =
        world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow, "choice": "b" }))).await.1;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["connection"]["account"], "conta-b");
    let id = done["connection"]["id"].as_str().expect("id").to_owned();
    assert_eq!(world.get("/api/connections").await["connections"].as_array().map(Vec::len), Some(2));
    let gone = world.send(Method::DELETE, &format!("/api/connections/{id}"), None).await;
    assert_eq!(gone.0, StatusCode::NO_CONTENT);
    assert_eq!(world.get("/api/connections").await["connections"].as_array().map(Vec::len), Some(1));
    let expired = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": "x" }))).await.1;
    assert_eq!(expired["state"], "failed");
    assert_eq!(
        world.send(Method::POST, "/api/connections/nope/start", Some(json!({ "fields": {} }))).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_s_calls_reach_the_connection_as_declared_and_come_back_as_answered() {
    let world = World::new().await;
    let call = |action: &str, args: Value| json!({ "action": action, "args": args });
    let send = |action: &str, args: Value| world.send(Method::POST, "/api/connections/c1/call", Some(call(action, args)));
    let issue = send("desk.issue", json!({ "issue": "K-1" })).await;
    assert_eq!(issue.0, StatusCode::OK, "{}", issue.1);
    assert_eq!(issue.1["url"], "https://desk.test/K-1");
    assert_eq!(issue.1["ref"], "K-1", "the connector's answer, not reshaped by the core");
    let projects = send("desk.projects", json!({})).await;
    assert_eq!(projects.0, StatusCode::OK, "{}", projects.1);
    assert_eq!(projects.1[1], json!({ "id": "2", "key": "OPS", "name": "Operações" }));
    let files = send("code.files_diff", json!({ "bid": "o/r#3" })).await.1;
    assert_eq!(files[0]["path"], "a.rs");
    let sent = world.provider.calls.lock().expect("calls").clone();
    assert!(sent.iter().any(|(action, args)| action == "desk.issue" && args["issue"] == "K-1"));
    let unknown = send("x.y", json!({})).await;
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST);
    let missing =
        world.send(Method::POST, "/api/connections/zz/call", Some(call("desk.issue", json!({ "issue": "K" })))).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn models_branding_and_attachments() {
    let world = World::new().await;
    let models = world.get("/api/models").await;
    assert_eq!(models["default"], "m1");
    assert_eq!(models["models"][0]["id"], "m1");
    assert_eq!(models["models"][0]["efforts"], json!([]));
    fixture("models", &models);
    let branding = world.get("/api/branding").await;
    assert_eq!(
        (&branding["name"], &branding["logo"], &branding["theme"], &branding["language"]),
        (&json!(brand::NAME), &json!("/api/branding/logo"), &json!("system"), &json!("pt-BR"))
    );
    let (status, saved) = world.send(Method::PUT, "/api/branding", Some(json!({ "theme": "dark" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["theme"], "dark");
    fixture("branding", &world.get("/api/branding").await);
    let bad = world.send(Method::PUT, "/api/branding", Some(json!({ "theme": "rosa" }))).await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);

    let boundary = "fronteira";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"nota.txt\"\r\nContent-Type: text/plain\r\n\r\nolá\r\n--{boundary}--\r\n"
    );
    let request = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/api/attachments")
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(axum::body::Body::from(body))
        .expect("request");
    let response = tower::ServiceExt::oneshot(world.router.clone(), request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = http_body_util::BodyExt::collect(response.into_body()).await.expect("body").to_bytes();
    let uploaded: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!((uploaded["name"].as_str(), uploaded["size"].as_u64()), (Some("nota.txt"), Some(4)));
    let with_file = json!({ "text": "com anexo", "issue": null, "model": "auto", "attachments": [uploaded["id"]] });
    assert_eq!(world.send(Method::POST, "/api/items", Some(with_file)).await.0, StatusCode::OK);

    let big = "a".repeat(10 * 1024 * 1024 + 1);
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"grande.txt\"\r\nContent-Type: text/plain\r\n\r\n{big}\r\n--{boundary}--\r\n"
    );
    let request = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/api/attachments")
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(axum::body::Body::from(body))
        .expect("request");
    let response = tower::ServiceExt::oneshot(world.router.clone(), request).await.expect("response");
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_is_served_for_every_route_of_the_router_and_unknown_api_paths_are_json() {
    let world = World::new().await;
    for path in ["/", "/items/abc", "/items/abc/plan", "/settings/connections"] {
        let (status, body) = world.send(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.as_str().is_some_and(|page| page.contains("<title>page</title>")), "{path}: {body}");
    }
    let (status, script) = world.send(Method::GET, "/assets/app.js", None).await;
    assert_eq!((status, script.as_str()), (StatusCode::OK, Some("console.log(1)")));
    let (status, body) = world.send(Method::GET, "/api/nothing", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");
    let (status, _) = world.send(Method::GET, "/api/connections/oauth/callback?state=x&code=y", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_is_told_in_the_language_chosen_in_the_settings() {
    let world = World::new().await;
    let (_, body) = world.send(Method::GET, "/api/items/nothing/steps/plan", None).await;
    assert_eq!(body["error"]["message"], "Não há esse item.");
    let (status, _) = world.send(Method::PUT, "/api/branding", Some(json!({ "language": "en" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = world.send(Method::GET, "/api/items/nothing/steps/plan", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], json!({ "code": "not_found", "message": "There is no such item." }));
    let (_, body) = world.send(Method::PUT, "/api/branding", Some(json!({ "language": "fr" }))).await;
    assert_eq!(body["error"]["message"], "The language is en, es or pt-BR.");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_feed_tells_about_items_sessions_connections_and_branding() {
    let world = World::new().await;
    let mut feed = world.ctx_live.subscribe();
    world
        .send(
            Method::POST,
            "/api/items",
            Some(json!({ "text": "ao vivo", "issue": null, "model": "auto", "attachments": [] })),
        )
        .await;
    world.until("waiting", |item| item["group"] == "you").await;
    world.send(Method::PUT, "/api/branding", Some(json!({ "theme": "light" }))).await;
    let mut seen: Vec<Value> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(200), feed.recv()).await {
            Ok(Ok(text)) => seen.push(serde_json::from_str(&text.data).expect("json")),
            _ if seen.iter().any(|event| event["type"] == "branding")
                && seen.iter().any(|event| event["type"] == "session.status") =>
            {
                break;
            }
            _ => {}
        }
    }
    let types: Vec<&str> = seen.iter().filter_map(|event| event["type"].as_str()).collect();
    assert!(types.contains(&"item"), "{types:?}");
    assert!(types.contains(&"branding"), "{types:?}");
    assert!(types.contains(&"session.status"), "{types:?}");
    let first_item = seen.iter().find(|event| event["type"] == "item").cloned().expect("item event");
    fixture("live-item", &first_item);
    let status = seen.iter().find(|event| event["type"] == "session.status").cloned().expect("status");
    fixture("live-session-status", &status);
    let request = axum::http::Request::builder().uri("/api/live").body(axum::body::Body::empty()).expect("request");
    let response = tower::ServiceExt::oneshot(world.router.clone(), request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_are_compressed_for_clients_that_accept_it_but_the_live_feed_is_not() {
    let world = World::new().await;
    let asked = |uri: &str, encoding: &str| {
        axum::http::Request::builder()
            .uri(uri)
            .header("accept-encoding", encoding)
            .body(axum::body::Body::empty())
            .expect("request")
    };
    let plain = tower::ServiceExt::oneshot(world.router.clone(), asked("/api/branding", "identity")).await;
    let plain = plain.expect("response");
    assert!(plain.headers().get("content-encoding").is_none());
    let plain = http_body_util::BodyExt::collect(plain.into_body()).await.expect("body").to_bytes();
    for encoding in ["gzip", "br"] {
        let response = tower::ServiceExt::oneshot(world.router.clone(), asked("/api/branding", encoding)).await;
        let response = response.expect("response");
        assert_eq!(response.headers()["content-encoding"], encoding);
        let packed = http_body_util::BodyExt::collect(response.into_body()).await.expect("body").to_bytes();
        assert!(packed.len() < plain.len(), "{encoding}: {} of {}", packed.len(), plain.len());
    }
    let live = tower::ServiceExt::oneshot(world.router.clone(), asked("/api/live", "gzip, br")).await;
    let live = live.expect("response");
    assert_eq!(live.headers()["content-type"], "text/event-stream");
    assert!(live.headers().get("content-encoding").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_saved_without_its_choice_learns_the_only_one_and_a_sign_in_with_none_fails() {
    let world = World::new().await;
    let record = store::ConnectionRecord {
        id: "c2".into(),
        provider: "picky".into(),
        label: "Picky".into(),
        account: Some("Picky".into()),
        capabilities: vec!["desk".into()],
        settings: json!({}),
    };
    world.store.save_connection(&record).expect("connection");
    let grant = connectors::Grant::bearer("tok");
    world.connectors.keeper().store().save(&domain::connection::ConnectionId::from("c2"), &grant).await.expect("grant");
    let call = json!({ "action": "desk.search", "args": { "query": "x" } });
    let found = world.send(Method::POST, "/api/connections/c2/call", Some(call)).await;
    assert_eq!(found.0, StatusCode::OK, "{}", found.1);
    assert_eq!(found.1["issues"][0]["title"], "only.test");
    let kept = world.store.connection("c2").expect("store").expect("record");
    assert_eq!(kept.settings["site"], "only.test");
    let started = world.send(Method::POST, "/api/connections/picky/start", Some(json!({ "fields": {} }))).await.1;
    let flow = started["flow"].clone();
    let mut last = Value::Null;
    for _ in 0..3 {
        last = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    }
    assert_eq!(last["state"], "failed", "{last}");
    assert!(last["message"].as_str().is_some_and(|text| text.contains("Picky")), "{last}");
    assert_eq!(world.store.connections().expect("store").len(), 2, "nothing was saved without a choice");
}

async fn asked_on(port: u16, request: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.expect("read");
    answer
}

fn request(method: &str, path: &str, origin: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\norigin: {origin}\r\ncontent-type: application/json\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_hands_the_token_to_the_listening_port_only_from_the_origin_it_was_opened_on() {
    let world = World::new().await;
    let started = world.send(Method::POST, "/api/connections/handoff/start", Some(json!({ "fields": {} }))).await.1;
    let port = support::handoff_port();
    assert_eq!(started["url"], format!("{}/auth?port={port}", support::HANDOFF_ORIGIN), "{started}");
    let flow = started["flow"].as_str().expect("flow").to_owned();
    let origin = support::HANDOFF_ORIGIN;
    let preflight = asked_on(port, &request("OPTIONS", "/api/token", origin, "")).await;
    assert!(preflight.starts_with("HTTP/1.1 204"), "{preflight}");
    assert!(preflight.contains(&format!("access-control-allow-origin: {origin}")), "{preflight}");
    assert!(preflight.contains("access-control-allow-private-network: true"), "{preflight}");
    let stranger = asked_on(port, &request("OPTIONS", "/api/token", "https://evil.test", "")).await;
    assert!(stranger.starts_with("HTTP/1.1 403"), "{stranger}");
    let status = asked_on(port, &request("GET", "/api/status", origin, "")).await;
    assert!(status.starts_with("HTTP/1.1 200") && status.contains(r#"{"needsToken":true}"#), "{status}");
    let pending = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    assert_eq!(pending["state"], "pending", "{pending}");
    let posted = asked_on(port, &request("POST", "/api/token", origin, r#"{"token":"squ_9"}"#)).await;
    assert!(posted.starts_with("HTTP/1.1 200") && posted.ends_with("OK"), "{posted}");
    let done = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    assert_eq!(
        (done["state"].clone(), done["connection"]["label"].clone()),
        (json!("done"), json!("handoff:squ_9")),
        "{done}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_comes_back_to_the_connections_screen_after_signing_in() {
    let world = World::new().await;
    let started = world.send(Method::POST, "/api/connections/web/start", Some(json!({ "fields": {} }))).await.1;
    assert_eq!(started["returns"], true);
    let flow = started["flow"].as_str().expect("flow").to_owned();
    let url = started["url"].as_str().expect("url");
    let state = url.split(['?', '&']).find_map(|pair| pair.strip_prefix("state=")).expect("state");
    let request = axum::http::Request::builder()
        .uri(format!("/oauth/callback?error=access_denied&state={state}"))
        .body(axum::body::Body::empty())
        .expect("request");
    let response = tower::ServiceExt::oneshot(world.router.clone(), request).await.expect("response");
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().expect("location").to_owned();
    assert_eq!(location, format!("/settings/connections?connect=web&flow={flow}"));
    let polled = world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": flow }))).await.1;
    assert_eq!(polled["state"], "failed");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_token_connects_without_a_browser_and_is_kept_without_expiry() {
    let world = World::new().await;
    let listed = world.get("/api/connections").await;
    let web = listed["providers"].as_array().and_then(|all| all.iter().find(|p| p["key"] == "web")).cloned();
    let main = web.as_ref().map(|web| web["offers"].clone()).unwrap_or_default();
    assert_eq!(main, json!({ "capabilities": ["desk"], "actions": 1 }), "the main way says what it offers");
    let alternative = web.map(|web| web["alternatives"][0].clone()).unwrap_or_default();
    assert_eq!(alternative["offers"], json!({ "capabilities": ["Código"], "actions": 1 }), "named by the connector");
    assert_eq!(alternative["signIn"], "token", "{alternative}");
    assert_eq!(alternative["fields"][0]["secret"], true);
    assert_eq!(alternative["fields"][0]["help"], "Gere o token.");
    assert_eq!(alternative["fields"][0]["value"], Value::Null);
    assert_eq!(alternative["fields"][1]["value"], "web.test");
    let start = |token: &str| json!({ "fields": { "token": token }, "method": "api_token" });
    let empty = world.send(Method::POST, "/api/connections/web/start", Some(start("  "))).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST, "{}", empty.1);
    let refused = world.send(Method::POST, "/api/connections/web/start", Some(start("recusado"))).await.1;
    let polled =
        world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": refused["flow"] }))).await.1;
    assert_eq!(polled["state"], "failed", "{polled}");
    let (status, started) = world.send(Method::POST, "/api/connections/web/start", Some(start(" zt-123 "))).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["kind"], "token");
    let done =
        world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": started["flow"] }))).await.1;
    assert_eq!(done["state"], "done", "{done}");
    let id = done["connection"]["id"].as_str().expect("id").to_owned();
    let kept = world.connectors.keeper().store().load(&domain::connection::ConnectionId::from(id.as_str())).await;
    let kept = kept.expect("store").expect("grant");
    assert_eq!(
        (kept.access_token.as_str(), kept.expires_at, kept.method.as_deref()),
        ("zt-123", None, Some("api_token"))
    );
    assert_eq!(done["connection"]["capabilities"], json!(["code"]), "the token way offers only its own capabilities");
    let record = world.store.connections_of(domain::principal::LOCAL_USER).expect("listed");
    let record = record.into_iter().find(|record| record.id == id).expect("kept");
    let connection = domain::connection::Connection {
        id: domain::connection::ConnectionId::from(id.as_str()),
        provider: domain::connection::ProviderKey::from("web"),
        label: record.label.clone(),
        account: String::new(),
        capabilities: ["desk", "code"].map(domain::connection::Capability::from).to_vec(),
    };
    let refused = world.connectors.call(&connection, &json!({}), "desk.search", &json!({}), "k1").await;
    assert!(refused.is_err_and(|error| error.message.contains("not offered")));
    assert!(world.connectors.call(&connection, &json!({}), "code.repos", &json!({}), "k2").await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setting_typed_with_the_token_reaches_the_account_but_not_the_token() {
    let world = World::new().await;
    let start = json!({ "fields": { "token": "zt-9", "site": " eu.web " }, "method": "api_token" });
    let (status, started) = world.send(Method::POST, "/api/connections/web/start", Some(start)).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let done =
        world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": started["flow"] }))).await.1;
    assert_eq!(done["connection"]["label"], "eu.web", "{done}");
    let id = done["connection"]["id"].as_str().expect("id").to_owned();
    let kept = world.connectors.keeper().store().load(&domain::connection::ConnectionId::from(id.as_str())).await;
    assert_eq!(kept.expect("store").expect("grant").access_token, "zt-9");
}

fn folder(world: &World, name: &str) -> String {
    let path = world.dir.path().join(name);
    std::fs::create_dir_all(&path).expect("dir");
    std::fs::canonicalize(path).expect("path").to_string_lossy().into_owned()
}

async fn application(world: &World, repo: &str) -> (String, String) {
    let body = json!({
        "name": "Loja",
        "repositories": [{ "bindings": { "code": { "connection": "c1", "value": repo } }, "directory": support::app_folder(world.dir.path(), "web") }],
    });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let id = made["id"].as_str().expect("id").to_owned();
    (id, made["repositories"][0]["id"].as_str().expect("repository").to_owned())
}

fn kept(world: &World, item: &Value) -> Value {
    let id = domain::workflow::ItemId::from(item["id"].as_str().expect("id"));
    world.handle.item(&id).expect("store").expect("item").input
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_item_needs_no_issue_and_keeps_the_base_branch_chosen_per_repository() {
    support::declare_repositories();
    let world = World::new().await;
    let (app, repository) = application(&world, "acme/web").await;
    let body = json!({
        "text": "Exportar relatórios", "sources": [], "model": "auto", "attachments": [], "application": app,
        "git": { repository.clone(): { "base": " release/2 ", "head": "" } },
    });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["sources"], json!([]));
    assert_eq!(item["origin"], Value::Null);
    assert_eq!(item["workflow"], "default");
    assert_eq!(
        item["git"],
        json!([{ "repository": repository, "name": "acme/web", "base": "release/2", "head": "feature/exportar-relatorios" }])
    );
    let input = kept(&world, &item);
    assert_eq!(input["git"][&repository]["base"], "release/2", "what the person chose wins over the flow");
    assert!(input["issue"].is_null());

    let stranger = json!({ "text": "x", "application": app, "git": { "nope": { "base": "main" } } });
    assert_eq!(world.send(Method::POST, "/api/items", Some(stranger)).await.0, StatusCode::BAD_REQUEST);
    let unknown = json!({ "text": "x", "workflow": "nenhum" });
    assert_eq!(world.send(Method::POST, "/api/items", Some(unknown)).await.0, StatusCode::BAD_REQUEST);
    let odd = json!({ "text": "x", "sources": [{ "kind": "ticket", "subject": "K-1" }] });
    assert_eq!(world.send(Method::POST, "/api/items", Some(odd)).await.0, StatusCode::BAD_REQUEST);
    let declared = json!({ "text": "", "sources": [{ "kind": "task", "connection": "c1", "subject": "T-9" }] });
    let (status, task) = world.send(Method::POST, "/api/items", Some(declared)).await;
    assert_eq!(status, StatusCode::OK, "the kind a connector declares is an origin: {task}");
    assert_eq!(task["title"], "T-9");
    assert_eq!(task["sources"][0]["kind"], "task");
    let branch = json!({ "sources": [{ "kind": "branch", "subject": "feature/x" }], "application": app });
    let (status, item) = world.send(Method::POST, "/api/items", Some(branch)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["title"], "feature/x");
    assert_eq!(kept(&world, &item)["git"][&repository]["head"], "feature/x", "the branch asked for wins over the flow");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_origin_is_read_through_the_code_connection_and_finds_its_repository() {
    let world = World::new().await;
    let alone = json!({ "text": "", "sources": [{ "kind": "proposal", "connection": "c1", "subject": "3" }] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(alone.clone())).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(kept(&world, &item)["git"], json!({ "": { "base": "main", "head": "h" } }), "the only repository");
    application(&world, "acme/web").await;
    let (status, error) = world.send(Method::POST, "/api/items", Some(alone)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no application has the repository");
    assert!(error["error"]["message"].as_str().is_some_and(|text| text.contains("o/r")), "{error}");

    let (app, repository) = application(&world, "o/r").await;
    let body = json!({
        "text": "", "sources": [{ "kind": "proposal", "connection": null, "subject": "3" }],
        "model": "auto", "attachments": [],
    });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["title"], "proposal");
    assert_eq!(item["workflow"], "reviews", "the workflow that accepts proposals");
    assert_eq!(item["sources"][0]["kind"], "proposal");
    assert_eq!(item["sources"][0]["key"], "o/r#3");
    assert_eq!(item["sources"][0]["repository"], repository);
    assert_eq!(item["output"]["key"], "o/r#3");
    assert_eq!(item["git"][0]["base"], "main");
    assert_eq!(item["git"][0]["head"], "h");
    let input = kept(&world, &item);
    assert_eq!(input["application"]["id"], app, "the application of the repository");
    assert_eq!(input["git"][&repository]["base"], "main");
    assert_eq!(input["git"][&repository]["head"], "h");
    assert!(input["issue"].is_null());
    let asked = world.provider.calls.lock().expect("calls").clone();
    assert!(asked.iter().any(|(action, args)| action == "code.proposal" && args["bid"] == "3"));

    let chosen = json!({
        "text": "Revisar", "workflow": "default", "attachments": [],
        "sources": [{ "kind": "proposal", "subject": "3" }, { "kind": "issue", "connection": "c1", "subject": "K-1" }],
    });
    let (status, item) = world.send(Method::POST, "/api/items", Some(chosen)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "default");
    assert_eq!(item["title"], "Revisar");
    assert_eq!(item["origin"]["key"], "o/r#3", "the first source is the origin");
    assert_eq!(item["sources"][1]["key"], "K-1");
    assert!(kept(&world, &item)["issue"].is_null());
}

const DECLARED: &str = r#"
import { workflow, step } from "sdk";
const look = step({ name: "look", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({}); } });
export default workflow({ name: "declared", default: true, accepts: ["text"], steps: [look()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_new_item_without_a_workflow_goes_to_the_one_that_declares_itself_the_default() {
    let world = World::with(&[("workflows/declared.ts", DECLARED)], Vec::new()).await;
    let body = json!({ "text": "Exportar relatórios", "model": "auto", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "declared");
    let named = json!({ "text": "Exportar", "workflow": brand::workflow::DEFAULT.get(), "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(named)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], brand::workflow::DEFAULT.get(), "a workflow asked by name still wins");
}

const GATHERS: &str = r#"
import { workflow, step } from "sdk";
const look = step({ name: "look", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({}); } });
export default workflow({ name: "gathers", groups: { link: "join" }, accepts: ["text"], steps: [look()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_workflow_that_declares_it_groups_items_is_exposed_and_its_items_say_they_group() {
    let world =
        World::with(&[("workflows/gathers.ts", GATHERS), ("workflows/declared.ts", DECLARED)], Vec::new()).await;
    let commands = json!({ "link": "join", "unlink": "unlink" });
    assert_eq!(world.get("/api/workflows/grouping").await, json!({ "workflow": "gathers", "commands": commands }));
    let bundle = json!({ "text": "Entrega", "workflow": "gathers", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(bundle)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["groups"], commands);
    assert_eq!(item["aside"], false);
    let plain = json!({ "text": "Exportar", "workflow": "declared", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(plain)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["groups"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_workflow_that_groups_items_there_is_no_grouping_workflow() {
    let world = World::with(&[("workflows/declared.ts", DECLARED)], Vec::new()).await;
    assert_eq!(world.get("/api/workflows/grouping").await, json!({ "workflow": null, "commands": null }));
}

async fn requested(world: &World, wanted: impl Fn(&domain::PromptRequest) -> bool) -> domain::PromptRequest {
    for _ in 0..200 {
        if let Some(found) = world.engine.requests().into_iter().rfind(|request| wanted(request)) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the agent never got that request")
}

const BTW: &str = r#"
import { workflow } from "sdk";
import { aside } from "workflows/steps";
export default workflow({
  name: "btw", aside: true, accepts: [], triggers: [], statuses: ["Conversando", "Feito"],
  steps: [aside({ agent: "aside", status: "Conversando", doneStatus: "Feito" })],
});
"#;

const ASIDE: &str = "---\nname: aside\ndescription: Answers.\npermissionMode: plan\n---\n\nAnswer it.\n";

#[tokio::test(flavor = "multi_thread")]
async fn btw_becomes_an_item_that_talks_in_the_application_folder_until_it_is_closed() {
    let world = World::with(&[("workflows/btw.ts", BTW), ("agents/aside.md", ASIDE)], support::script()).await;
    let (app, _) = application(&world, "acme/web").await;
    let body = json!({ "text": " o swagger está atualizado? ", "application": app, "model": "auto" });
    let (status, item) = world.send(Method::POST, "/api/btw", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "btw");
    assert_eq!(item["aside"], true);
    assert_eq!(item["title"], "o swagger está atualizado?");
    let id = item["id"].as_str().expect("id").to_owned();
    let asked =
        requested(&world, |r| r.session.command.is_none() && r.prompt.text == "o swagger está atualizado?").await;
    assert_eq!(asked.session.agent.as_ref().map(|agent| agent.name.as_str()), Some("aside"));
    assert_eq!(asked.session.cwd.to_string_lossy(), folder(&world, "web"), "the folder itself, not a worktree");
    assert_eq!(asked.policy.permission, domain::PermissionMode::Plan);
    let waiting = world.until("talking", |item| item["group"] == "you").await;
    assert_eq!(waiting["status"], "Conversando");
    assert!(kept(&world, &waiting).get("issue").is_none(), "no desk issue");
    let closed = json!({ "action": "close", "payload": null });
    let answered = world.send(Method::POST, &format!("/api/items/{id}/steps/aside/input"), Some(closed)).await;
    assert_eq!(answered.0, StatusCode::NO_CONTENT, "{}", answered.1);
    let done = world.until("closed", |item| item["group"] == "delivered").await;
    assert_eq!(done["status"], "Feito");
    assert!(done["archivedAt"].is_null());
    let archive = format!("/api/items/{id}/archive");
    assert_eq!(world.send(Method::POST, &archive, Some(json!({}))).await.0, StatusCode::NO_CONTENT);
    world.until("archived", |item| item["archivedAt"].is_string()).await;
    assert_eq!(world.send(Method::DELETE, &archive, None).await.0, StatusCode::NO_CONTENT);
    world.until("back", |item| item["id"] == id.as_str() && item["archivedAt"].is_null()).await;
    let nope = world.send(Method::POST, "/api/items/nope/archive", Some(json!({}))).await;
    assert_eq!(nope.0, StatusCode::NOT_FOUND);
    assert!(world.provider.calls.lock().expect("calls").is_empty(), "no provider was called");
    let empty = json!({ "text": "  ", "application": app });
    assert_eq!(world.send(Method::POST, "/api/btw", Some(empty)).await.0, StatusCode::BAD_REQUEST);
    let nowhere = json!({ "text": "oi?" });
    assert_eq!(world.send(Method::POST, "/api/btw", Some(nowhere)).await.0, StatusCode::BAD_REQUEST);
}

const ANSWERS: &str = r#"
import { workflow, step } from "sdk";
const look = step({ name: "look", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({}); } });
export default workflow({ name: "answers", aside: true, accepts: [], steps: [look()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_side_question_goes_to_the_workflow_that_declares_it_answers_them() {
    let world = World::with(&[("workflows/answers.ts", ANSWERS)], Vec::new()).await;
    let repo = world.dir.path().join("repo").to_string_lossy().into_owned();
    let body = json!({ "name": "Loja", "repositories": [{ "directory": repo }] });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let app = made["id"].as_str().expect("id").to_owned();
    let body = json!({ "text": "qual porta?", "application": app, "model": "auto" });
    let (status, item) = world.send(Method::POST, "/api/btw", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "answers");
    assert_eq!(item["aside"], true);
}

const MINE: &str = r#"
import { workflow, step } from "sdk";
const look = step({ name: "look", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({}); } });
export default workflow({
  name: "mine", default: true, aside: true, groups: { link: "add", unlink: "drop" }, accepts: ["text"], steps: [look()],
});
"#;

async fn owning(world: &World, workflow: &str) -> String {
    let folder = world.dir.path().join("mine");
    let file = folder.join(brand::DIR).join("workflows/mine.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, workflow).expect("write");
    let body =
        json!({ "name": "Própria", "workflow": "mine", "repositories": [{ "directory": folder.to_string_lossy() }] });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["id"].as_str().expect("id").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_s_own_workflow_is_accepted_and_wins_its_choices_over_the_shared_ones() {
    let shared =
        [("workflows/declared.ts", DECLARED), ("workflows/answers.ts", ANSWERS), ("workflows/gathers.ts", GATHERS)];
    let world = World::with(&shared, Vec::new()).await;
    let app = owning(&world, MINE).await;
    let body = json!({ "text": "Exportar", "application": app, "model": "auto", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "mine");
    assert_eq!(item["groups"], json!({ "link": "add", "unlink": "drop" }));
    assert_eq!(item["aside"], true);
    let named = json!({ "text": "Exportar", "workflow": "mine", "attachments": [] });
    assert_eq!(world.send(Method::POST, "/api/items", Some(named)).await.0, StatusCode::BAD_REQUEST);
    let commands = json!({ "link": "add", "unlink": "drop" });
    let own = world.get(&format!("/api/workflows/grouping?application={app}")).await;
    assert_eq!(own, json!({ "workflow": "mine", "commands": commands }));
    assert_eq!(world.get("/api/workflows/grouping").await["workflow"], "gathers");
    let asked = json!({ "text": "qual porta?", "application": app, "model": "auto" });
    let (status, item) = world.send(Method::POST, "/api/btw", Some(asked)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "mine");
    let plain = json!({ "text": "Exportar", "model": "auto", "attachments": [] });
    assert_eq!(world.send(Method::POST, "/api/items", Some(plain)).await.1["workflow"], "declared");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_accepts_a_skill_only_its_repository_declares() {
    let world = World::new().await;
    let folder = world.dir.path().join("own-skill");
    let file = folder.join(brand::DIR).join("skills/tidy/SKILL.md");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, "---\nname: tidy\ndescription: Keep it tidy.\n---\nTidy up.\n").expect("write");
    let repositories = json!([{ "directory": folder.to_string_lossy() }]);
    let body = json!({ "name": "Arrumada", "skills": ["tidy"], "repositories": repositories });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["skills"], json!(["tidy"]));
    let elsewhere = json!({ "name": "Sem pasta", "skills": ["tidy"], "repositories": [] });
    assert_eq!(world.send(Method::POST, "/api/applications", Some(elsewhere)).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_can_be_turned_off_and_back_on() {
    let world = World::new().await;
    assert_eq!(world.get("/api/browser").await["enabled"], json!(true));
    let (status, off) = world.send(Method::PUT, "/api/browser", Some(json!({ "enabled": false }))).await;
    assert_eq!((status, &off["enabled"]), (StatusCode::OK, &json!(false)));
    assert_eq!(world.get("/api/browser").await["enabled"], json!(false));
    let (status, _) = world.send(Method::PUT, "/api/browser", Some(json!({ "enabled": "no" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, on) = world.send(Method::PUT, "/api/browser", Some(json!({ "enabled": true }))).await;
    assert_eq!(on["enabled"], json!(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_kill_switch_answers_for_an_item_and_for_an_agent() {
    let world = World::new().await;
    let missing = world.send(Method::POST, "/api/items/nope/kill", Some(json!({}))).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(missing.1["error"]["code"], "not_found");
    let none = world.send(Method::POST, "/api/agents/nobody/kill", Some(json!({}))).await;
    assert_eq!(none.0, StatusCode::OK, "{}", none.1);
    assert_eq!(none.1, json!({ "stopped": [], "failed": [] }));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ai_provider_offers_its_subscription_and_the_api_key_way_it_declares() {
    agent_engine::providers::install_fixtures();
    let world = World::new().await;
    let listed = world.get("/api/connections").await;
    let other =
        listed["providers"].as_array().and_then(|all| all.iter().find(|p| p["key"] == "other-sub")).cloned();
    let other = other.unwrap_or_default();
    assert_eq!((other["signIn"].as_str(), other.get("method")), (Some("device"), None), "{other}");
    let way = other["alternatives"][0].clone();
    assert_eq!((way["key"].as_str(), way["signIn"].as_str()), (Some("api_key"), Some("token")), "{way}");
    assert_eq!(way["fields"][0]["secret"], true, "{way}");
    let start = |key: &str| json!({ "fields": { "key": key }, "method": "api_key" });
    let empty = world.send(Method::POST, "/api/connections/other-sub/start", Some(start(" "))).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST, "{}", empty.1);
    let unknown = json!({ "fields": {}, "method": "nope" });
    let (status, _) = world.send(Method::POST, "/api/connections/other-sub/start", Some(unknown)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, started) =
        world.send(Method::POST, "/api/connections/other-sub/start", Some(start("key-123"))).await;
    assert_eq!((status, started["kind"].as_str()), (StatusCode::OK, Some("token")), "{started}");
    let done =
        world.send(Method::POST, "/api/connections/device/poll", Some(json!({ "flow": started["flow"] }))).await.1;
    assert_eq!(done["state"], "done", "{done}");
    assert!(done["connection"]["id"].as_str().is_some_and(|id| id.starts_with("ai:other-sub:")), "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_composer_options_come_from_the_connector_and_run_its_read_action() {
    let world = World::new().await;
    let listed = world.get("/api/connections").await;
    let fake = listed["providers"].as_array().expect("providers").iter().find(|p| p["key"] == "fake").cloned();
    let picks = fake.map(|provider| provider["picks"].clone()).unwrap_or_default();
    let keys: Vec<&str> = picks.as_array().expect("picks").iter().filter_map(|pick| pick["key"].as_str()).collect();
    assert_eq!(keys, ["task", "issue", "pull"]);
    assert_eq!(picks[0]["label"], "Importar tarefa");
    assert_eq!(picks[0]["searches"], true);
    let call = |args: Value| json!({ "action": "pick", "args": args });
    let found = world.send(Method::POST, "/api/connections/c1/call", Some(call(json!({ "pick": "task", "query": "corr", "bound": "OPS" })))).await;
    assert_eq!(found.0, StatusCode::OK, "{}", found.1);
    assert_eq!(found.1, json!([{ "key": "K-1", "title": "Corrigir", "detail": "", "badge": false, "default": false, "muted": false }]));
    let sent = world.provider.calls.lock().expect("calls").clone();
    assert!(sent.iter().any(|(action, args)| action == "desk.search" && args["project"] == "OPS" && args["query"] == "corr"));
    let undeclared = world.send(Method::POST, "/api/connections/c1/call", Some(call(json!({ "pick": "branch", "query": "" })))).await;
    assert_eq!(undeclared.0, StatusCode::BAD_REQUEST);
    let unknown = world.send(Method::POST, "/api/connections/c1/call", Some(call(json!({ "pick": "nada" })))).await;
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_failed_sign_in_says_is_text_and_never_runs() {
    let world = World::new().await;
    let uri = "/oauth/callback?error_description=%3Cscript%3Ealert(%27x%27)%3C%2Fscript%3E%22%26";
    let request = Request::builder().uri(uri).body(Body::empty()).expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    let policy = response.headers().get("content-security-policy").and_then(|value| value.to_str().ok());
    assert!(policy.is_some_and(|policy| policy.contains("default-src 'none'")), "{policy:?}");
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    let page = String::from_utf8_lossy(&bytes);
    assert!(!page.contains("<script"), "{page}");
    assert!(page.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;&quot;&amp;"), "{page}");
}

#[tokio::test(flavor = "multi_thread")]
async fn git_asks_the_code_connection_for_the_credential_of_a_clone() {
    let world = World::new().await;
    let owner = world.store.owner_of(store::ownership::CONNECTION, "c1").expect("owner");
    let lent = store::Lent { owner: &owner, connection: "c1", expires: 4_000_000_000 };
    world.store.put_loan("tok", lent, 0).expect("token");
    let asked = async |token: &str, peer: &str, forwarded: bool| {
        let mut request = Request::builder()
            .uri("/api/git/credentials?url=https://code.test/acme/web")
            .header("authorization", format!("Bearer {token}"))
            .extension(axum::extract::ConnectInfo(peer.parse::<std::net::SocketAddr>().expect("peer")));
        if forwarded {
            request = request.header("x-forwarded-for", "1.2.3.4");
        }
        let request = request.body(Body::empty()).expect("request");
        let response = world.router.clone().oneshot(request).await.expect("response");
        let status = response.status();
        let bytes = response.into_body().collect().await.expect("body").to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    };
    let (status, body) = asked("tok", "127.0.0.1:50000", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, "username=x-access-token\npassword=segredo\n");
    for (token, peer, forwarded) in
        [("nope", "127.0.0.1:1", false), ("tok", "10.0.0.9:1", false), ("tok", "127.0.0.1:1", true)]
    {
        assert_eq!(asked(token, peer, forwarded).await.0, StatusCode::NOT_FOUND, "{token} {peer} {forwarded}");
    }
    let (status, _) = world.send(Method::GET, "/api/git/credentials/tok?url=https://code.test/acme/web", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a token is never part of the address");
    world.store.set_owner(store::ownership::CONNECTION, "c1", "somebody-else").expect("given away");
    assert_eq!(asked("tok", "127.0.0.1:1", false).await.0, StatusCode::NOT_FOUND);
    world.store.set_owner(store::ownership::CONNECTION, "c1", &owner).expect("given back");
    assert_eq!(asked("tok", "127.0.0.1:1", false).await.0, StatusCode::NOT_FOUND, "it was taken back for good");
    let sent = world.provider.calls.lock().expect("calls").clone();
    assert!(sent.iter().any(|(action, args)| action == "code.git_credentials" && args["url"] == "https://code.test/acme/web"));
}

async fn asked(world: &World, wanted: impl Fn(&domain::PromptRequest) -> bool) -> domain::PromptRequest {
    for _ in 0..500 {
        if let Some(found) = world.engine.requests().into_iter().find(|request| wanted(request)) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the request never reached the agent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_wakes_the_idle_conversation_and_the_person_follows_answers_and_closes_the_channel() {
    let world = World::new().await;
    let item = |text: &str| json!({ "text": text, "issue": null, "model": "auto", "attachments": [] });
    world.send(Method::POST, "/api/items", Some(item("login"))).await;
    let login = world.until("the agent ran", |item| item["group"] == "you").await["id"].as_str().expect("id").to_owned();
    let orchestrator = &*world.handle;
    let reset = orchestrator.create_item("default", json!({ "title": "reset" })).expect("reset");
    let post = orchestrator.post().expect("messages");
    let me = domain::mail::Me { item: Some(reset.to_string()), ..domain::mail::Me::default() };
    let outgoing = domain::mail::Outgoing { to: &login, text: "qual branch do login?", reply_to: None };
    domain::mail::Mail::send(post.as_ref(), &me, &outgoing).expect("sent");

    let woken = asked(&world, |request| request.prompt.text.contains("qual branch do login?")).await;
    assert_eq!(woken.session.resume.as_ref().map(|session| session.0.as_str()), Some(SESSION));
    let from = woken.prompt.shown.and_then(|shown| shown.from).expect("said to come from a task");
    assert_eq!(from, "session reset");

    let read = world.get(&format!("/api/items/{login}/messages")).await;
    let channel = &read["channels"][0];
    assert_eq!((&channel["task"]["title"], &channel["task"]["open"]), (&json!("reset"), &json!(true)));
    assert_eq!((&channel["messages"][0]["mine"], &channel["blocked"]), (&json!(false), &json!(false)));
    fixture("messages", &read);
    let answer = json!({ "to": reset, "text": "feature/login" });
    let sent = world.send(Method::POST, &format!("/api/items/{login}/messages"), Some(answer.clone())).await;
    assert_eq!(sent.0, StatusCode::NO_CONTENT, "{}", sent.1);
    let closed = json!({ "blocked": true });
    let path = format!("/api/items/{login}/messages/{reset}");
    assert_eq!(world.send(Method::POST, &path, Some(closed)).await.0, StatusCode::NO_CONTENT);
    assert!(domain::mail::Mail::send(post.as_ref(), &me, &outgoing).is_err_and(|error| error.contains("closed")));
    let refused = world.send(Method::POST, &format!("/api/items/{login}/messages"), Some(answer)).await;
    assert_eq!(refused.0, StatusCode::CONFLICT);
    let empty = json!({ "to": reset, "text": " " });
    let bad = world.send(Method::POST, &format!("/api/items/{login}/messages"), Some(empty)).await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
}
