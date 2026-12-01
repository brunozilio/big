#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use domain::principal::{LOCAL_USER, UserId};
use serde_json::json;
use support::World;

#[tokio::test(flavor = "multi_thread")]
async fn in_local_mode_the_one_person_creates_a_group_joins_it_renames_it_and_deletes_it() {
    server::force_auth_mode(server::AuthMode::Local);
    let world = World::new().await;
    let (status, created) = world.send(Method::POST, "/api/groups", Some(json!({ "id": "loja", "name": "Loja" }))).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let member = format!("/api/groups/loja/members/{LOCAL_USER}");
    let (status, joined) = world.send(Method::PUT, &member, Some(json!({ "role": "member" }))).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(joined["members"], json!([{ "user": LOCAL_USER, "role": "member" }]), "{joined}");
    let held = world.store.memberships_of(&UserId::local()).expect("memberships");
    assert_eq!(held.iter().map(|membership| membership.group.as_str()).collect::<Vec<_>>(), ["loja"]);
    let (status, renamed) = world.send(Method::PATCH, "/api/groups/loja", Some(json!({ "name": "Vendas" }))).await;
    assert_eq!((status, renamed["name"].as_str()), (StatusCode::OK, Some("Vendas")), "{renamed}");
    let (status, refused) = world.send(Method::PATCH, "/api/groups/loja", Some(json!({ "name": " " }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let listed = world.get("/api/admin/directory/groups").await;
    assert_eq!(listed["items"][0]["name"], "Vendas", "{listed}");
    let (status, _) = world.send(Method::DELETE, "/api/groups/loja", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let listed = world.get("/api/admin/directory/groups").await;
    assert_eq!(listed["items"], json!([]), "{listed}");
    assert!(world.store.memberships_of(&UserId::local()).expect("memberships").is_empty());
    let (status, _) = world.send(Method::DELETE, "/api/groups/loja", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_follows_the_group_it_is_asked_in_without_choosing_an_application() {
    server::force_auth_mode(server::AuthMode::Local);
    let world = World::new().await;
    let (status, _) = world.send(Method::POST, "/api/groups", Some(json!({ "id": "loja", "name": "Loja" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(world.get("/api/me/groups").await.as_array().map(Vec::len), Some(1), "only who is in the group sees it");
    let member = format!("/api/groups/loja/members/{LOCAL_USER}");
    let (status, _) = world.send(Method::PUT, &member, Some(json!({ "role": "member" }))).await;
    assert_eq!(status, StatusCode::OK);
    let groups = world.get("/api/me/groups").await;
    assert_eq!((&groups[0]["id"], &groups[0]["name"]), (&json!("group:loja"), &json!("Loja")), "{groups}");
    assert_eq!((&groups[1]["id"], &groups[1]["personal"]), (&json!(LOCAL_USER), &json!(true)), "{groups}");
    let application = store::Application { id: "shop".into(), name: "XPTO".into(), ..store::Application::default() };
    world.store.save_application(&application).expect("application");
    world.store.set_owner(store::ownership::APPLICATION, "shop", "group:loja").expect("owner");
    let asked = |group: &str| json!({ "text": "Corrigir", "inGroup": group, "model": "auto", "attachments": [] });
    let (status, item) = world.send(Method::POST, "/api/items", Some(asked("group:loja"))).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["application"]["id"], "shop", "{item}");
    let inbox = world.get("/api/conversations").await;
    assert_eq!(inbox["conversations"][0]["inGroup"], "group:loja", "{inbox}");
    let (status, item) = world.send(Method::POST, "/api/items", Some(asked(LOCAL_USER))).await;
    assert_eq!((status, &item["application"]["id"]), (StatusCode::OK, &json!(null)), "{item}");
    let (status, refused) = world.send(Method::POST, "/api/items", Some(asked("group:outro"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}
