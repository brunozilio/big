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
