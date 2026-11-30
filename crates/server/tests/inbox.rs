#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use domain::permission::{Allowed, Behavior, Grant, Rule, allowed};
use serde_json::{Value, json};
use support::World;

fn asking_before_the_issue_is_read() {
    let tool = domain::mcp::served_name(
        &domain::mcp::connectors_server(),
        &domain::mcp::connector_tool("Fake", "desk.issue"),
    );
    let list = Allowed::of([Rule::new(Grant::Tool(tool), Behavior::Ask)]);
    allowed::install(list, Arc::new(|_: &Allowed| {}), Arc::new(domain::permission::Manual::at(1)));
}

async fn inbox_until(world: &World, what: &str, check: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    for _ in 0..400 {
        let found = world.get("/api/inbox").await.as_array().cloned().unwrap_or_default();
        if check(&found) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never reached {what}: {}", world.get("/api/inbox").await)
}

async fn created(world: &World, text: &str) -> String {
    let made = json!({ "text": text, "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    item["id"].as_str().expect("id").to_owned()
}

fn of<'a>(found: &'a [Value], item: &str, kind: &str) -> Option<&'a Value> {
    found.iter().find(|entry| entry["item"]["id"] == item && entry["kind"] == kind)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_and_a_permission_from_two_items_wait_together_and_are_answered_from_the_inbox() {
    let world = World::new().await;
    asking_before_the_issue_is_read();
    let first = created(&world, "Corrigir o login").await;
    let second = created(&world, "Trocar o logo").await;
    let both = |found: &[Value]| of(found, &first, "notice").is_some() && of(found, &second, "notice").is_some();
    let found = inbox_until(&world, "both reviews", both).await;
    let review = of(&found, &first, "notice").expect("review");
    assert_eq!(review["item"]["title"], "Corrigir o login");
    assert_eq!(review["item"]["step"], "approve");
    assert_eq!(review["item"]["stepLabel"], "Aprovação");
    assert_eq!(review["item"]["open"], first.as_str());
    assert_eq!(review["blocks"][1]["type"], "actions");
    let path = format!("/api/items/{first}/steps/approve/input");
    let (status, body) = world.send(Method::POST, &path, Some(json!({ "action": "approve", "payload": null }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let asked = |found: &[Value]| of(found, &first, "permission").is_some() && of(found, &second, "notice").is_some();
    let found = inbox_until(&world, "the permission next to the other review", asked).await;
    let permission = of(&found, &first, "permission").expect("permission");
    assert!(permission["session"].is_null(), "{permission}");
    assert_eq!(permission["event"]["type"], "permission");
    assert_eq!(permission["event"]["resolution"], "pending");
    let path = "/api/inbox/respond";
    let ask = permission["id"].clone();
    let wrong = json!({ "ask": ask, "response": { "kind": "ask", "answers": [] } });
    assert_eq!(world.send(Method::POST, path, Some(wrong)).await.0, StatusCode::BAD_REQUEST);
    let allowed = json!({ "ask": ask, "response": { "kind": "permission", "decision": "allowed" } });
    let (status, body) = world.send(Method::POST, path, Some(allowed.clone())).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    world.until("delivered", |item| item["id"] == first.as_str() && item["group"] == "delivered").await;
    let found = world.get("/api/inbox").await.as_array().cloned().unwrap_or_default();
    assert!(found.iter().all(|entry| entry["item"]["id"] != first.as_str()), "{found:?}");
    assert!(of(&found, &second, "notice").is_some(), "{found:?}");
    assert_eq!(world.send(Method::POST, path, Some(allowed)).await.0, StatusCode::NOT_FOUND);
}

const HELD: &str = r#"
import { workflow } from "sdk";
import { wait } from "workflows/steps/general.js";
export default workflow({ name: "held", default: true, steps: [wait({ id: "hold", label: "Conferência própria", human: "Confira." })] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_a_question_that_no_longer_waits_is_refused_and_says_so() {
    let world = World::new().await;
    let item = created(&world, "Corrigir o login").await;
    let found = inbox_until(&world, "the review", |found| of(found, &item, "notice").is_some()).await;
    let entry = of(&found, &item, "notice").expect("review");
    let asked = entry["asked"].as_str().expect("the inbox says which question it is").to_owned();
    let step = world.get(&format!("/api/items/{item}/steps/approve")).await;
    assert_eq!(step["asked"], asked.as_str(), "the step says the same");
    let path = format!("/api/items/{item}/steps/approve/input");
    let other = json!({ "action": "approve", "payload": null, "asked": "another" });
    let (status, body) = world.send(Method::POST, &path, Some(other)).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::CONFLICT, &json!("late")), "{body}");
    let said = body["error"]["message"].as_str().unwrap_or_default();
    assert!(said.contains("não espera mais resposta"), "{said}");
    let given = json!({ "action": "approve", "payload": null, "asked": asked });
    let (status, body) = world.send(Method::POST, &path, Some(given.clone())).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the question still waited: {body}");
    let (status, body) = world.send(Method::POST, &path, Some(given)).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::CONFLICT, &json!("late")), "{body}");
    let late = json!({ "ask": entry["id"], "asked": asked, "response": { "action": "approve" } });
    let (status, body) = world.send(Method::POST, "/api/inbox/respond", Some(late)).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::CONFLICT, &json!("late")), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_of_a_workflow_only_its_application_declares_keeps_its_label_in_the_inbox() {
    let world = World::new().await;
    let folder = world.dir.path().join("held");
    let file = folder.join(brand::DIR).join("workflows/held.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, HELD).expect("write");
    let body = json!({ "name": "Própria", "workflow": "held", "repositories": [{ "directory": folder.to_string_lossy() }] });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let app = made["id"].as_str().expect("id").to_owned();
    let item = json!({ "text": "Conferir", "application": app, "model": "auto", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(item)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["workflow"], "held");
    let id = item["id"].as_str().expect("id").to_owned();
    let found = inbox_until(&world, "the held step", |found| found.iter().any(|entry| entry["item"]["id"] == id.as_str())).await;
    let entry = found.iter().find(|entry| entry["item"]["id"] == id.as_str()).expect("entry");
    assert_eq!(entry["item"]["step"], "hold");
    assert_eq!(entry["item"]["stepLabel"], "Conferência própria");
}
