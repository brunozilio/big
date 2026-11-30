#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use domain::principal::LOCAL_USER;
use domain::routing_rules::{AiRule, Run, read_fields};
use serde_json::{Value, json};
use support::World;

fn area<'a>(directory: &'a Value, name: &str) -> &'a Value {
    directory["areas"].as_array().and_then(|areas| areas.iter().find(|area| area["name"] == name)).expect("area")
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
    assert_eq!(person(&with_login, "Bia")["password"], true, "{with_login}");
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

async fn nested(world: &World) -> (String, String, String) {
    let (_, made) = world.send(Method::POST, "/api/admin/directory/areas", Some(json!({ "name": "Engenharia" }))).await;
    let engineering = id(area(&made, "Engenharia"));
    let (_, made) = world
        .send(Method::POST, "/api/admin/directory/areas", Some(json!({ "name": "Pagamentos", "parent": engineering })))
        .await;
    let payments = id(area(&made, "Pagamentos"));
    let (_, made) = world.send(Method::POST, "/api/admin/directory/people", Some(json!({ "name": "Caio" }))).await;
    (engineering, payments, id(person(&made, "Caio")))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_in_a_nested_area_belongs_to_the_area_above_and_cycles_are_refused() {
    let world = local_world().await;
    let (engineering, payments, caio) = nested(&world).await;
    let member = format!("/api/admin/directory/areas/{payments}/people/{caio}");
    let (status, joined) = world.send(Method::PUT, &member, None).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    let areas = &person(&joined, "Caio")["areas"];
    assert_eq!(
        areas,
        &json!([{ "area": payments, "via": null }, { "area": engineering, "via": payments }]),
        "{joined}"
    );
    let up = format!("/api/admin/directory/areas/{engineering}");
    let (status, refused) = world.send(Method::PATCH, &up, Some(json!({ "parent": payments }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let loop_back = format!("/api/admin/directory/areas/{payments}/areas/{engineering}");
    let (status, refused) = world.send(Method::PUT, &loop_back, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, moved) = world
        .send(Method::PATCH, &format!("/api/admin/directory/areas/{payments}"), Some(json!({ "parent": "" })))
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(area(&moved, "Pagamentos")["parent"], Value::Null, "{moved}");
    let (status, grouped) =
        world.send(Method::PUT, &format!("/api/admin/directory/areas/{engineering}/areas/{payments}"), None).await;
    assert_eq!(status, StatusCode::OK, "{grouped}");
    assert_eq!(area(&grouped, "Engenharia")["areas"], json!([payments]), "{grouped}");
    assert_eq!(person(&grouped, "Caio")["areas"].as_array().map(Vec::len), Some(2), "{grouped}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routing_rule_on_the_area_above_matches_a_person_of_the_area_inside() {
    let world = local_world().await;
    let (engineering, payments, caio) = nested(&world).await;
    world.send(Method::PUT, &format!("/api/admin/directory/areas/{payments}/people/{caio}"), None).await;
    let fields = read_fields(&json!([{ "key": "area", "fact": "person.teams", "values": "teams" }]));
    let run = Run { owner: Some(&caio), item: None, role: None, provider: None, agent: None };
    let facts = orchestrator::ai_routing::facts_by(&world.store, run, &fields);
    let rule: AiRule =
        serde_json::from_value(json!({ "when": [{ "field": "area", "values": [engineering] }] })).expect("rule");
    assert!(rule.matches(&facts), "{:?}", facts.of("area"));
    let elsewhere: AiRule =
        serde_json::from_value(json!({ "when": [{ "field": "area", "values": ["outra"] }] })).expect("rule");
    assert!(!elsewhere.matches(&facts));
}
