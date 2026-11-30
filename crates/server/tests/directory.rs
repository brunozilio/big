#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use domain::principal::LOCAL_USER;
use domain::routing_rules::{AiRule, Run, read_fields};
use serde_json::{Value, json};
use support::World;

fn id(value: &Value) -> String {
    value["id"].as_str().expect("id").to_owned()
}

async fn local_world() -> World {
    server::force_auth_mode(server::AuthMode::Local);
    World::new().await
}

const PEOPLE: &str = "/api/admin/directory/people";
const GROUPS: &str = "/api/admin/directory/groups";

async fn named(world: &World, path: &str, name: &str) -> String {
    let (status, made) = world.send(Method::POST, path, Some(json!({ "name": name }))).await;
    assert_eq!((status, made["name"].as_str()), (StatusCode::OK, Some(name)), "{made}");
    id(&made)
}

async fn listed(world: &World, path: &str) -> Vec<String> {
    let page = world.get(path).await;
    page["items"].as_array().expect("items").iter().map(id).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn locally_people_are_created_edited_and_removed_and_the_local_person_is_listed() {
    let world = local_world().await;
    let page = world.get(PEOPLE).await;
    assert_eq!((page["items"][0]["id"].as_str(), page["items"][0]["self"].as_bool()), (Some(LOCAL_USER), Some(true)), "{page}");
    let ana = named(&world, PEOPLE, "Ana Souza").await;
    assert!(ana.starts_with("u-"), "{ana}");
    let (status, refused) = world.send(Method::POST, PEOPLE, Some(json!({ "name": " " }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let bia = json!({ "name": "Bia", "email": "bia@example.com", "password": "senha-boa-123" });
    let (status, made) = world.send(Method::POST, PEOPLE, Some(bia)).await;
    assert_eq!((status, &made["external"]), (StatusCode::OK, &json!(false)), "{made}");
    assert!(made.get("password").is_none(), "{made}");
    let path = format!("{PEOPLE}/{ana}");
    let (status, taken) = world.send(Method::PATCH, &path, Some(json!({ "name": "Ana", "email": "bia@example.com" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{taken}");
    let (status, edited) = world.send(Method::PATCH, &path, Some(json!({ "name": "Ana", "email": "ana@example.com" }))).await;
    assert_eq!((status, edited["email"].as_str()), (StatusCode::OK, Some("ana@example.com")), "{edited}");
    assert_eq!(world.get(&path).await["name"], "Ana");
    let (status, _) = world.send(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = world.send(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = world.send(Method::DELETE, &format!("{PEOPLE}/{LOCAL_USER}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn locally_a_group_gets_a_member_whose_role_changes_and_is_renamed_and_deleted() {
    let world = local_world().await;
    let (payments, caio) = (named(&world, GROUPS, "Pagamentos").await, named(&world, PEOPLE, "Caio").await);
    let member = format!("{GROUPS}/{payments}/people/{caio}");
    let members = format!("{PEOPLE}?group={payments}");
    for role in ["member", "lead"] {
        let (status, _) = world.send(Method::PUT, &member, Some(json!({ "role": role }))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let page = world.get(&members).await;
        assert_eq!((page["items"][0]["id"].as_str(), page["items"][0]["role"].as_str()), (Some(caio.as_str()), Some(role)));
    }
    assert_eq!(listed(&world, &format!("{GROUPS}?person={caio}")).await, [payments.as_str()]);
    assert!(listed(&world, &format!("{GROUPS}?without={caio}")).await.is_empty());
    assert_eq!(listed(&world, &format!("{PEOPLE}?outOf={payments}")).await, [LOCAL_USER]);
    let (status, refused) = world.send(Method::PUT, &member, Some(json!({ "role": "boss" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let path = format!("{GROUPS}/{payments}");
    let (status, renamed) = world.send(Method::PATCH, &path, Some(json!({ "name": "Cobrança" }))).await;
    assert_eq!((status, id(&renamed), renamed["name"].as_str()), (StatusCode::OK, payments.clone(), Some("Cobrança")));
    let (status, _) = world.send(Method::DELETE, &member, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(listed(&world, &members).await.is_empty());
    let (status, _) = world.send(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = world.send(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_directory_is_read_in_pages_and_searched_on_the_server() {
    let world = local_world().await;
    for n in 0..9 {
        named(&world, GROUPS, &format!("Operações {n}")).await;
    }
    named(&world, GROUPS, "Loja").await;
    let mut seen: Vec<String> = Vec::new();
    let mut path = format!("{GROUPS}?q=OPERACOES&limit=4");
    let mut pages = 0;
    loop {
        let page = world.get(&path).await;
        pages += 1;
        seen.extend(page["items"].as_array().expect("items").iter().map(|item| item["name"].as_str().expect("name").to_owned()));
        let Some(next) = page["next"].as_str() else { break };
        let cursor: String = next.bytes().map(|byte| format!("%{byte:02X}")).collect();
        path = format!("{GROUPS}?q=OPERACOES&limit=4&cursor={cursor}");
    }
    assert_eq!((pages, seen), (3, (0..9).map(|n| format!("Operações {n}")).collect::<Vec<_>>()));
    let (status, _) = world.send(Method::GET, &format!("{GROUPS}?cursor=x"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routing_rule_on_a_group_matches_its_direct_members() {
    let world = local_world().await;
    let (payments, caio) = (named(&world, GROUPS, "Pagamentos").await, named(&world, PEOPLE, "Caio").await);
    let member = format!("{GROUPS}/{payments}/people/{caio}");
    world.send(Method::PUT, &member, Some(json!({ "role": "member" }))).await;
    let fields = read_fields(&json!([{ "key": "group", "fact": "person.groups", "values": "groups" }]));
    let run = Run { owner: Some(&caio), item: None, role: None, purpose: None, provider: None, agent: None };
    let facts = orchestrator::ai_routing::facts_by(&world.store, run, &fields);
    let rule = |wanted: &str| -> AiRule {
        serde_json::from_value(json!({ "when": [{ "field": "group", "values": [wanted] }] })).expect("rule")
    };
    assert!(rule(&payments).matches(&facts), "{:?}", facts.of("group"));
    assert!(!rule("outro").matches(&facts));
}
