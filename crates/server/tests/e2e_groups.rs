#![allow(clippy::expect_used, clippy::panic, reason = "a failed step stops the test")]

mod e2e;

use e2e::Hub;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_group_workflow_runs_to_the_plan_with_no_member_left() {
    let hub = Hub::new();
    let server = hub.start().await;
    server.store.create_group("a", "A").expect("group");
    server.store.set_service_owner("service:workflow:default", "group:a").expect("account of the group");
    let id = server.create(json!({ "text": "Reiniciar no meio", "issue": null, "model": "auto", "attachments": [] })).await;
    let listed = server.get("/api/items").await;
    let item = listed.as_array().expect("items").iter().find(|item| item["id"] == id).expect("the item");
    assert_eq!(item["owner"], "service:workflow:default");
    server.approve_plan(&id).await;
    server.store.remove_member("a", &domain::principal::UserId("local".into())).expect("nobody left");
    assert!(server.store.memberships_of(&domain::principal::UserId("local".into())).expect("read").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_made_by_the_platform_runs_with_the_account_of_its_workflow() {
    let hub = Hub::new();
    let server = hub.start().await;
    server.store.create_group("a", "A").expect("group");
    server.store.set_service_owner("service:workflow:default", "group:a").expect("account of the group");
    let item = server.handle.create_item("default", json!({ "title": "Rotina" })).expect("created");
    let stored = server.store.item(&item).expect("read").expect("item");
    assert_eq!(stored.input["owner"], "service:workflow:default");
}
