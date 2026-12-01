#![allow(clippy::expect_used, clippy::panic, reason = "a failed step stops the test")]

mod support;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use domain::workflow::{ItemId, StepState};
use serde_json::{Value, json};
use store::ConnectionRecord;
use support::{Extra, World};

const BOOKS: &str = "connectors/books/index.ts";

const FILES: [(&str, &str); 2] = [
    ("workflows/settle.ts", include_str!("fixtures/spaces/workflows/settle.ts")),
    ("skills/tidy/SKILL.md", include_str!("fixtures/spaces/skills/tidy/SKILL.md")),
];

async fn with_books() -> World {
    connectors::memory::install(Arc::new(connectors::memory::MemoryValues::default()));
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spaces");
    let books = connectors::scripted::ScriptedProvider::load_in(Some(&folder), BOOKS).expect("the books");
    let record = ConnectionRecord {
        id: "c-books".into(),
        provider: "books".into(),
        label: "Compras".into(),
        account: Some("Financeiro".into()),
        capabilities: vec!["books".into()],
        settings: json!({}),
    };
    let files = FILES.to_vec();
    World::equipped(Extra { providers: vec![Arc::new(books)], connections: vec![record], files, ..Extra::default() }).await
}

fn finance() -> Value {
    json!({
        "name": "Financeiro",
        "bindings": { "books": { "connection": "c-books", "value": "",
            "fields": { "company": { "value": "acme", "label": "ACME Indústria" } } } },
        "repositories": [],
        "workflow": " settle ",
        "skills": ["tidy", " ", "tidy"],
        "instructions": " Só liquide o que foi aprovado. ",
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_space_with_its_own_books_and_no_repository_runs_an_item_from_start_to_end() {
    let world = with_books().await;
    let (status, space) = world.send(Method::POST, "/api/applications", Some(finance())).await;
    assert_eq!(status, StatusCode::OK, "{space}");
    assert_eq!(space["repositories"], json!([]));
    assert_eq!((&space["workflow"], &space["skills"]), (&json!("settle"), &json!(["tidy"])));
    assert_eq!(space["instructions"], "Só liquide o que foi aprovado.");
    let item = json!({ "text": "Conferir o lançamento 4521", "issue": null, "model": "auto", "attachments": [], "application": space["id"] });
    let (status, created) = world.send(Method::POST, "/api/items", Some(item)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["workflow"], "settle", "the space's default workflow");
    let id = created["id"].as_str().expect("id").to_owned();
    world.until("the approval waits", |found| found["id"] == id.as_str() && found["current"] == "approval").await;
    let approve = json!({ "action": "approve", "payload": {} });
    let (status, said) =
        world.send(Method::POST, &format!("/api/items/{id}/steps/approval/input"), Some(approve)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{said}");
    let mut done = None;
    for _ in 0..400 {
        done = world.handle.item(&ItemId::from(id.as_str())).expect("store").filter(|item| item.is_ended());
        if done.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let done = done.expect("the item ends");
    for step in ["entry", "check", "approval", "deliver"] {
        assert_eq!(
            done.step(step, Some("main")).map(|run| run.state),
            Some(StepState::Passed),
            "{step}: {:?}",
            done.steps
        );
    }
    let released = &done.step("deliver", Some("main")).expect("deliver").output;
    assert!(released.to_string().contains("SET-4521"), "{released}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_space_refuses_a_default_workflow_or_a_skill_that_does_not_exist_and_lists_its_own_items() {
    let world = with_books().await;
    let mut wrong = finance();
    wrong["workflow"] = json!("nao-existe");
    assert_eq!(world.send(Method::POST, "/api/applications", Some(wrong)).await.0, StatusCode::BAD_REQUEST);
    let mut unknown = finance();
    unknown["skills"] = json!(["tidy", "conciliacao"]);
    let (status, refused) = world.send(Method::POST, "/api/applications", Some(unknown)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused["error"]["message"].as_str().is_some_and(|text| text.contains("conciliacao")), "{refused}");
    let space = world.send(Method::POST, "/api/applications", Some(finance())).await.1;
    let mine = json!({ "text": "Conferir o lançamento 4533", "issue": null, "model": "auto", "attachments": [], "application": space["id"] });
    let loose = json!({ "text": "Revisar o contrato", "issue": null, "model": "auto", "attachments": [], "workflow": "settle" });
    for body in [mine, loose] {
        assert_eq!(world.send(Method::POST, "/api/items", Some(body)).await.0, StatusCode::OK);
    }
    let id = space["id"].as_str().expect("id");
    let listed = world.get(&format!("/api/items?application={id}")).await;
    let titles: Vec<&str> = listed.as_array().into_iter().flatten().filter_map(|item| item["title"].as_str()).collect();
    assert_eq!(titles, ["Conferir o lançamento 4533"]);
    assert_eq!(world.get("/api/items").await.as_array().map(Vec::len), Some(2));
}
