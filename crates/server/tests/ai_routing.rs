#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::Method;
use domain::ModelProvider;
use domain::principal::{Principal, UserId};
use domain::tenancy::TeamRole;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::World;
use tower::ServiceExt;

const KEYED: ModelProvider = ModelProvider::new("keyed");
const DEVICE: ModelProvider = ModelProvider::new("device-sub");

fn signed(world: &World, user: &str) -> String {
    let person = Principal { user: UserId(user.into()), email: format!("{user}@example.com"), name: user.to_owned() };
    world.store.ensure_user(&person, 0).expect("user");
    let token = format!("token-{user}");
    let hashed = platform::crypto::hex(&platform::crypto::sha256(token.as_bytes()));
    world.store.open_session(&hashed, &person.user, 0, i64::MAX).expect("session");
    format!("{}_session={token}", brand::COMMAND.replace('-', "_"))
}

fn administrator(world: &World, user: &str) -> String {
    let cookie = signed(world, user);
    world.store.set_roles(&UserId(user.into()), "assigned", &["admin".to_owned()]).expect("admin");
    cookie
}

async fn send(world: &World, cookie: &str, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:7999")
        .header("cookie", cookie);
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    let response = world.router.clone().oneshot(request.body(body).expect("request")).await.expect("response");
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

struct Rig {
    world: World,
    boss: String,
    ana: String,
    key: String,
    personal: String,
}

async fn rig() -> Rig {
    server::force_auth_mode(server::AuthMode::Shared);
    agent_engine::providers::install_testing();
    let world = World::new().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    for (team, name) in [("a", "Time A"), ("b", "Time B")] {
        world.store.create_team(team, name).expect("team");
        world.store.set_member(team, &UserId("ana".into()), TeamRole::Member).expect("member");
    }
    world.client.connect_provider(KEYED, None, json!({ "key": "sk-key-0123456789aaaa" })).expect("a service key");
    let tokens = r#"{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"a@x.io"}"#;
    world.client.connect_provider(DEVICE, None, json!({ "key": tokens })).expect("a person's subscription");
    let (_, listed) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
    let of = |provider: &str| {
        let found = accounts.iter().find(|account| account["provider"] == provider);
        found.and_then(|account| account["ref"].as_str()).map(str::to_owned).expect("listed")
    };
    let (key, personal) = (of("keyed"), of("device-sub"));
    Rig { world, boss, ana, key, personal }
}

fn rule(id: &str, subjects: Value, accounts: &[&str], falls_back: bool) -> Value {
    json!({
        "id": id, "name": format!("Rule {id}"), "subjects": subjects, "role": null, "accounts": accounts,
        "model": null, "spread": "order", "usageCap": 90, "fallsBack": falls_back,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_reads_and_changes_the_ai_routing() {
    let Rig { world, boss, ana, key, .. } = rig().await;
    let saved = json!({ "rules": [rule("o", json!([{ "kind": "org" }]), &[&key], false)] });
    let preview = json!({ "person": "ana", "role": null });
    assert_eq!(send(&world, &ana, Method::GET, "/api/ai/routing", None).await.0, 403);
    assert_eq!(send(&world, &ana, Method::PUT, "/api/ai/routing", Some(saved.clone())).await.0, 403);
    assert_eq!(send(&world, &ana, Method::POST, "/api/ai/routing/preview", Some(preview)).await.0, 403);
    let (status, listed) = send(&world, &boss, Method::PUT, "/api/ai/routing", Some(saved)).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["rules"][0]["id"], "o");
    assert_eq!(listed["rules"][0]["role"], Value::Null);
    let roles: Vec<&str> =
        listed["roles"].as_array().into_iter().flatten().filter_map(|role| role["key"].as_str()).collect();
    assert!(roles.contains(&"main") && roles.contains(&"small"), "{listed}");
    assert!(listed["roles"].as_array().into_iter().flatten().all(|role| role["label"].is_string()));
    let teams = listed["subjects"]["teams"].to_string();
    assert!(teams.contains("Time A") && teams.contains("Time B"), "{teams}");
    assert!(listed["subjects"]["people"].to_string().contains("\"ana\""), "{listed}");
    let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
    let keyed = accounts.iter().find(|account| account["ref"] == key.as_str()).expect("the key");
    assert_eq!((&keyed["way"], &keyed["status"]), (&json!("api"), &json!("ok")), "{keyed}");
    let device = accounts.iter().find(|account| account["provider"] == "device-sub").expect("the subscription");
    assert_eq!((&device["way"], &device["status"]), (&json!("subscription"), &json!("blocked")), "{device}");
    assert!(device["reason"].is_string(), "{device}");
    let (_, again) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!(again["rules"], listed["rules"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_naming_what_does_not_exist_or_two_organization_rules_are_refused() {
    let Rig { world, boss, key, .. } = rig().await;
    let put = |rules: Vec<Value>| send(&world, &boss, Method::PUT, "/api/ai/routing", Some(json!({ "rules": rules })));
    let org = json!([{ "kind": "org" }]);
    let (status, refused) = put(vec![rule("x", org.clone(), &["keyed:gone"], false)]).await;
    assert_eq!(status, 400, "{refused}");
    assert!(refused.to_string().contains("keyed:gone"), "{refused}");
    let (status, _) = put(vec![rule("x", json!([{ "kind": "team", "id": "nope" }]), &[&key], false)]).await;
    assert_eq!(status, 400);
    let mut capped = rule("x", org.clone(), &[&key], false);
    capped["usageCap"] = json!(0);
    assert_eq!(put(vec![capped]).await.0, 400);
    let mut giant = rule("x", org.clone(), &[&key], false);
    giant["role"] = json!("giant");
    assert_eq!(put(vec![giant]).await.0, 400);
    let (status, _) = put(vec![rule("x", org.clone(), &[&key], false), rule("y", org.clone(), &[&key], false)]).await;
    assert_eq!(status, 400, "one organization rule per role");
    let mut small = rule("rule-1764400000000-1", org.clone(), &[&key], false);
    small["role"] = json!("small");
    let (status, saved) = put(vec![rule("x", org, &[&key], false), small]).await;
    assert_eq!(status, 200, "a new id made by the screen is kept: {saved}");
    assert_eq!(saved["rules"][1]["id"], "rule-1764400000000-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preview_picks_the_team_higher_in_the_list_and_falls_back_past_a_blocked_subscription() {
    let Rig { world, boss, key, personal, .. } = rig().await;
    let rules = json!({ "rules": [
        rule("mine", json!([{ "kind": "person", "id": "ana" }]), &[&personal], true),
        rule("team-b", json!([{ "kind": "team", "id": "b" }]), &[&key], false),
        rule("team-a", json!([{ "kind": "team", "id": "a" }]), &[&key], false),
        rule("org", json!([{ "kind": "org" }]), &[&key], false),
    ]});
    let (status, _) = send(&world, &boss, Method::PUT, "/api/ai/routing", Some(rules)).await;
    assert_eq!(status, 200);
    let preview = |person: &str| json!({ "person": person, "role": "main" });
    let (_, ana) = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(preview("ana"))).await;
    assert_eq!(ana["rule"], "mine", "{ana}");
    assert_eq!(ana["accounts"], json!([key]), "the organization's account after the blocked one: {ana}");
    assert_eq!(ana["skipped"][0]["ref"], personal.as_str(), "{ana}");
    assert!(ana["skipped"][0]["reason"].is_string() && ana.get("refusal").is_none(), "{ana}");
    world.store.set_ai_rules(&[]).expect("cleared");
    let rules = json!({ "rules": [
        rule("mine", json!([{ "kind": "person", "id": "ana" }]), &[&personal], false),
        rule("team-b", json!([{ "kind": "team", "id": "b" }]), &[&key], false),
        rule("team-a", json!([{ "kind": "team", "id": "a" }]), &[&key], false),
    ]});
    send(&world, &boss, Method::PUT, "/api/ai/routing", Some(rules)).await;
    let (_, ana) = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(preview("ana"))).await;
    assert_eq!((&ana["rule"], &ana["accounts"]), (&json!("mine"), &json!([])), "{ana}");
    assert!(ana["refusal"].as_str().is_some_and(|said| said.contains("Rule mine")), "{ana}");
    signed(&world, "bia");
    world.store.set_member("a", &UserId("bia".into()), TeamRole::Member).expect("member");
    world.store.set_member("b", &UserId("bia".into()), TeamRole::Member).expect("member");
    let (_, bia) = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(preview("bia"))).await;
    assert_eq!(bia["rule"], "team-b", "a person in two teams gets the rule higher in the list: {bia}");
    let (_, nobody) = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(preview("caio"))).await;
    assert_eq!((&nobody["rule"], &nobody["accounts"]), (&Value::Null, &json!([])), "{nobody}");
}
