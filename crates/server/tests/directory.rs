#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use domain::principal::LOCAL_USER;
use domain::routing_rules::{AiRule, Run, read_fields};
use serde_json::{Value, json};
use support::World;

fn group<'a>(directory: &'a Value, name: &str) -> &'a Value {
    directory["groups"].as_array().and_then(|groups| groups.iter().find(|group| group["name"] == name)).expect("group")
}

fn person<'a>(directory: &'a Value, name: &str) -> &'a Value {
    directory["people"]
        .as_array()
        .and_then(|people| people.iter().find(|person| person["name"] == name))
        .expect("person")
}

fn id(value: &Value) -> String {
    value["id"].as_str().expect("id").to_owned()
}

async fn local_world() -> World {
    server::force_auth_mode(server::AuthMode::Local);
    World::new().await
}

#[tokio::test(flavor = "multi_thread")]
async fn locally_people_are_created_edited_and_removed_and_the_local_person_is_listed() {
    let world = local_world().await;
    let listed = world.get("/api/admin/directory").await;
    assert_eq!(listed["me"], LOCAL_USER, "{listed}");
    assert!(listed["people"].as_array().expect("people").iter().any(|person| person["id"] == LOCAL_USER), "{listed}");
    let (status, made) =
        world.send(Method::POST, "/api/admin/directory/people", Some(json!({ "name": "Ana Souza" }))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let ana = id(person(&made, "Ana Souza"));
    assert!(ana.starts_with("u-"), "{ana}");
    let (status, refused) = world.send(Method::POST, "/api/admin/directory/people", Some(json!({ "name": " " }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, with_login) = world
        .send(
            Method::POST,
            "/api/admin/directory/people",
            Some(json!({ "name": "Bia", "email": "bia@example.com", "password": "senha-boa-123" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{with_login}");
    assert_eq!(person(&with_login, "Bia")["external"], false, "{with_login}");
    assert!(person(&with_login, "Bia").get("password").is_none(), "{with_login}");
    let path = format!("/api/admin/directory/people/{ana}");
    let (status, taken) =
        world.send(Method::PATCH, &path, Some(json!({ "name": "Ana", "email": "bia@example.com" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{taken}");
    let (status, edited) =
        world.send(Method::PATCH, &path, Some(json!({ "name": "Ana", "email": "ana@example.com" }))).await;
    assert_eq!((status, person(&edited, "Ana")["email"].as_str()), (StatusCode::OK, Some("ana@example.com")));
    let (status, removed) = world.send(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(!removed.to_string().contains(&ana), "{removed}");
    let (status, _) = world.send(Method::DELETE, &format!("/api/admin/directory/people/{LOCAL_USER}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

async fn payments(world: &World) -> (String, String) {
    let path = "/api/admin/directory/groups";
    let (status, made) = world.send(Method::POST, path, Some(json!({ "name": "Pagamentos" }))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let payments = id(group(&made, "Pagamentos"));
    let (_, made) = world.send(Method::POST, "/api/admin/directory/people", Some(json!({ "name": "Caio" }))).await;
    (payments, id(person(&made, "Caio")))
}

#[tokio::test(flavor = "multi_thread")]
async fn locally_a_group_gets_a_member_whose_role_changes_and_is_renamed_and_deleted() {
    let world = local_world().await;
    let (payments, caio) = payments(&world).await;
    let member = format!("/api/admin/directory/groups/{payments}/people/{caio}");
    let (status, joined) = world.send(Method::PUT, &member, Some(json!({ "role": "member" }))).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(person(&joined, "Caio")["groups"], json!([payments]), "{joined}");
    let (status, promoted) = world.send(Method::PUT, &member, Some(json!({ "role": "lead" }))).await;
    assert_eq!(status, StatusCode::OK, "{promoted}");
    assert_eq!(group(&promoted, "Pagamentos")["people"], json!([{ "person": caio, "role": "lead" }]), "{promoted}");
    let (status, refused) = world.send(Method::PUT, &member, Some(json!({ "role": "boss" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let path = format!("/api/admin/directory/groups/{payments}");
    let (status, renamed) = world.send(Method::PATCH, &path, Some(json!({ "name": "Cobrança" }))).await;
    assert_eq!((status, id(group(&renamed, "Cobrança"))), (StatusCode::OK, payments));
    let (status, left) = world.send(Method::DELETE, &member, None).await;
    assert_eq!(status, StatusCode::OK, "{left}");
    assert_eq!(person(&left, "Caio")["groups"], json!([]), "{left}");
    let (status, gone) = world.send(Method::DELETE, &path, None).await;
    assert_eq!((status, &gone["groups"]), (StatusCode::OK, &json!([])), "{gone}");
    let (status, _) = world.send(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routing_rule_on_a_group_matches_its_direct_members() {
    let world = local_world().await;
    let (payments, caio) = payments(&world).await;
    let member = format!("/api/admin/directory/groups/{payments}/people/{caio}");
    world.send(Method::PUT, &member, Some(json!({ "role": "member" }))).await;
    let fields = read_fields(&json!([{ "key": "group", "fact": "person.groups", "values": "groups" }]));
    let run = Run { owner: Some(&caio), item: None, role: None, provider: None, agent: None };
    let facts = orchestrator::ai_routing::facts_by(&world.store, run, &fields);
    let rule = |wanted: &str| -> AiRule {
        serde_json::from_value(json!({ "when": [{ "field": "group", "values": [wanted] }] })).expect("rule")
    };
    assert!(rule(&payments).matches(&facts), "{:?}", facts.of("group"));
    assert!(!rule("outro").matches(&facts));
}
