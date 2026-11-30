#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use store::ConnectionRecord;
use support::{World, fixture};

async fn connected(world: &World, fields: Value) -> (StatusCode, Value) {
    connected_as(world, fields, None).await
}

async fn connected_as(world: &World, fields: Value, connection: Option<&str>) -> (StatusCode, Value) {
    let body = json!({ "fields": fields, "connection": connection });
    let (status, started) = world.send(Method::POST, "/api/connections/mcp/start", Some(body)).await;
    if status != StatusCode::OK {
        return (status, started);
    }
    assert_eq!(started["kind"], "token", "{started}");
    let flow = json!({ "flow": started["flow"] });
    (status, world.send(Method::POST, "/api/connections/device/poll", Some(flow)).await.1)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_mcp_server_becomes_a_connection_whose_tools_every_run_gets() {
    let world = World::new().await;
    let listed = world.get("/api/connections").await;
    let shown = listed["providers"].as_array().into_iter().flatten().find(|p| p["key"] == "mcp");
    assert_eq!(shown.map(|p| &p["custom"]), Some(&json!(true)), "the MCP space is listed as a custom connection");
    assert_eq!(shown.map(|p| &p["accountDescription"]), Some(&json!("Customizado")));
    let unsafe_address = connected(&world, json!({ "url": "http://open.test/mcp", "label": "Docs" })).await;
    assert_eq!(unsafe_address.0, StatusCode::BAD_REQUEST, "{}", unsafe_address.1);
    let (status, done) = connected(&world, json!({ "url": " https://open.test/mcp ", "label": "Docs Abertos" })).await;
    assert_eq!((status, done["state"].as_str()), (StatusCode::OK, Some("done")), "{done}");
    assert_eq!(done["connection"]["label"], "Docs Abertos");
    assert_eq!(done["connection"]["capabilities"], json!(["mcp"]));
    let id = done["connection"]["id"].as_str().expect("id");
    let kept = json!({ "url": "https://open.test/mcp", "label": "Docs Abertos" });
    assert_eq!(done["connection"]["fields"], kept);
    let listed = world.get("/api/connections").await;
    let held = listed["connections"].as_array().into_iter().flatten().find(|held| held["id"] == id);
    assert_eq!(held.map(|held| &held["fields"]), Some(&kept), "a reconnection starts from what was entered");
    let record = world.store.connection(id).expect("store").expect("record");
    assert_eq!(record.settings["url"], "https://open.test/mcp");
    let call = json!({ "action": "mcp.tools", "args": {} });
    let (status, tools) = world.send(Method::POST, &format!("/api/connections/{id}/call"), Some(call)).await;
    assert_eq!((status, tools.clone()), (StatusCode::OK, json!([{ "name": "search" }])));
    fixture("call-mcp-tools", &tools);
    let body = json!({ "text": "procure nos docs", "issue": null, "model": "m1", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    world.until("the agent ran", |item| item["group"] == "you").await;
    let remote: Vec<domain::mcp::RemoteMcp> =
        world.engine.requests().into_iter().flat_map(|request| request.host.credentials.remote_mcp).collect();
    let expected = domain::mcp::RemoteMcp::named("Docs Abertos", "https://open.test/mcp", "");
    assert!(!remote.is_empty() && remote.iter().all(|found| Some(found) == expected.as_ref()), "{remote:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnecting_with_another_name_and_address_keeps_the_same_connection() {
    let world = World::new().await;
    let (_, done) = connected(&world, json!({ "url": "https://open.test/mcp", "label": "Docs" })).await;
    let id = done["connection"]["id"].as_str().expect("id");
    let moved = json!({ "url": "https://moved.test/mcp", "label": "Docs Novos" });
    let (_, again) = connected_as(&world, moved.clone(), Some(id)).await;
    assert_eq!((&again["connection"]["id"], &again["connection"]["fields"]), (&json!(id), &moved), "{again}");
    let held: Vec<ConnectionRecord> =
        world.store.connections().expect("listed").into_iter().filter(|held| held.provider == "mcp").collect();
    assert_eq!(held.iter().map(|held| held.label.as_str()).collect::<Vec<_>>(), ["Docs Novos"]);
    assert_eq!(connected_as(&world, moved.clone(), Some("c1")).await.0, StatusCode::NOT_FOUND, "of another provider");
    assert_eq!(connected_as(&world, moved, Some("gone")).await.0, StatusCode::NOT_FOUND);
}
