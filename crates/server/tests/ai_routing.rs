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

fn rule(id: &str, when: Value, uses: &[&str]) -> Value {
    json!({ "id": id, "name": format!("Rule {id}"), "when": when, "use": uses, "model": null, "spread": "order" })
}

fn book(rules: Vec<Value>) -> Value {
    json!({ "rules": rules, "pools": [], "accounts": [] })
}

fn field<'a>(listed: &'a Value, key: &str) -> &'a Value {
    let fields = listed["fields"].as_array().expect("fields");
    fields.iter().find(|field| field["key"] == key).expect("declared")
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_reads_and_changes_the_ai_routing() {
    let Rig { world, boss, ana, key, .. } = rig().await;
    let saved = json!({
        "rules": [
            { "id": "r-1", "name": "", "when": [{ "field": "team", "values": ["a"] }], "use": ["pool:p-1"],
              "model": null, "spread": "headroom" },
            { "id": "r-2", "name": "All", "when": [], "use": [key], "model": "keyed:big", "spread": "rotate" },
        ],
        "pools": [{ "id": "p-1", "name": "Shared", "accounts": [key] }],
        "accounts": [{ "ref": key, "usageCap": 80 }],
    });
    assert_eq!(send(&world, &ana, Method::GET, "/api/ai/routing", None).await.0, 403);
    assert_eq!(send(&world, &ana, Method::PUT, "/api/ai/routing", Some(saved.clone())).await.0, 403);
    let (status, listed) = send(&world, &boss, Method::PUT, "/api/ai/routing", Some(saved.clone())).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!((&listed["rules"], &listed["pools"]), (&saved["rules"], &saved["pools"]));
    let keys: Vec<&str> =
        listed["fields"].as_array().into_iter().flatten().filter_map(|field| field["key"].as_str()).collect();
    for wanted in ["person", "team", "role", "application", "workflow", "provider"] {
        assert!(keys.contains(&wanted), "{wanted}: {keys:?}");
    }
    assert!(listed["fields"].as_array().into_iter().flatten().all(|field| field["label"].is_string()));
    let roles = field(&listed, "role")["values"].to_string();
    assert!(roles.contains("\"main\"") && roles.contains("\"small\""), "{roles}");
    let teams = field(&listed, "team")["values"].to_string();
    assert!(teams.contains("Time A") && teams.contains("Time B"), "{teams}");
    assert!(field(&listed, "person")["values"].to_string().contains("\"ana\""), "{listed}");
    let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
    let keyed = accounts.iter().find(|account| account["ref"] == key.as_str()).expect("the key");
    assert_eq!((&keyed["way"], &keyed["status"]), (&json!("api"), &json!("ok")), "{keyed}");
    assert_eq!((&keyed["usageCap"], &keyed["usage"]), (&json!(80), &Value::Null), "{keyed}");
    let device = accounts.iter().find(|account| account["provider"] == "device-sub").expect("the subscription");
    assert_eq!((&device["way"], &device["status"]), (&json!("subscription"), &json!("blocked")), "{device}");
    assert!(device["reason"].is_string() && device["usageCap"].is_null(), "{device}");
    let (_, again) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!((&again["rules"], &again["accounts"]), (&listed["rules"], &listed["accounts"]));
    let gone = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(json!({ "person": "ana" }))).await;
    assert_ne!(gone.0, 200, "the preview is gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_book_naming_what_does_not_exist_is_refused_and_only_use_is_required() {
    let Rig { world, boss, key, .. } = rig().await;
    let put = |body: Value| send(&world, &boss, Method::PUT, "/api/ai/routing", Some(body));
    let (status, refused) = put(book(vec![rule("x", json!([]), &["keyed:gone"])])).await;
    assert_eq!(status, 400, "{refused}");
    assert!(refused.to_string().contains("keyed:gone"), "{refused}");
    assert_eq!(put(book(vec![rule("x", json!([]), &[])])).await.0, 400, "no account");
    assert_eq!(put(book(vec![rule("x", json!([]), &["pool:none"])])).await.0, 400, "no such pool");
    let planet = json!([{ "field": "planet", "values": ["mars"] }]);
    assert_eq!(put(book(vec![rule("x", planet, &[&key])])).await.0, 400, "no such field");
    let (status, said) = put(book(vec![rule("x", json!([{ "field": "team", "values": ["nope"] }]), &[&key])])).await;
    assert!(status == 400 && said.to_string().contains("nope"), "{said}");
    let giant = json!([{ "field": "role", "values": ["giant"] }]);
    assert_eq!(put(book(vec![rule("x", giant, &[&key])])).await.0, 400, "no such role");
    assert_eq!(put(book(vec![rule("x", json!([]), &[&key]), rule("x", json!([]), &[&key])])).await.0, 400);
    for cap in [json!(0), json!(101)] {
        let body = json!({ "rules": [], "pools": [], "accounts": [{ "ref": key, "usageCap": cap }] });
        assert_eq!(put(body).await.0, 400, "{cap}");
    }
    let pools =
        json!({ "rules": [], "pools": [{ "id": "p", "name": "", "accounts": ["keyed:gone"] }], "accounts": [] });
    assert_eq!(put(pools).await.0, 400);
    let empty = json!([{ "field": "team", "values": [] }]);
    assert_eq!(put(book(vec![rule("x", empty, &[&key])])).await.0, 400, "a condition needs a value");
    let nested = json!({ "rules": [], "pools": [{ "id": "p", "name": "", "accounts": ["pool:q"] }], "accounts": [] });
    assert_eq!(put(nested).await.0, 400, "pools hold accounts only");
    let bare = json!({
        "rules": [{ "id": "rule-1764400000000-1", "name": "", "when": [],
            "use": [key, "pool:empty"], "model": "", "spread": "order" }],
        "pools": [{ "id": "empty", "name": "", "accounts": [] }], "accounts": [{ "ref": key, "usageCap": null }],
    });
    let (status, saved) = put(bare).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["rules"][0]["id"], "rule-1764400000000-1", "the id made by the browser is kept");
    assert_eq!((&saved["rules"][0]["when"], &saved["rules"][0]["model"]), (&json!([]), &Value::Null));
}

fn routed(world: &World, owner: &str, role: &str) -> Option<domain::routing_rules::Routing> {
    let run = domain::routing_rules::Run { owner: Some(owner), role: Some(role), ..Default::default() };
    let facts = orchestrator::ai_routing::facts(&world.store, run);
    world.client.ai_route(&world.store.ai_routing().expect("book"), &facts)
}

#[tokio::test(flavor = "multi_thread")]
async fn matching_rules_chain_in_list_order_past_a_blocked_subscription() {
    let Rig { world, boss, key, personal, .. } = rig().await;
    let small = json!([{ "field": "role", "values": ["small"] }, { "field": "team", "values": ["a"] }]);
    let rules = book(vec![
        rule("mine", json!([{ "field": "person", "values": ["ana"] }]), &[&personal]),
        rule("team-b", json!([{ "field": "team", "values": ["b"] }]), &[&key]),
        rule("small", small, &[&key]),
    ]);
    assert_eq!(send(&world, &boss, Method::PUT, "/api/ai/routing", Some(rules)).await.0, 200);
    let ana = routed(&world, "ana", "main").expect("ana's rules");
    assert_eq!(ana.rule.as_deref(), Some("team-b"), "the person's rule had nothing usable: {ana:?}");
    assert_eq!(ana.accounts, [key]);
    assert_eq!(ana.matched, ["Rule mine", "Rule team-b"]);
    assert_eq!(ana.skipped[0].account, personal);
    signed(&world, "bia");
    world.store.set_member("a", &UserId("bia".into()), TeamRole::Member).expect("member");
    assert!(routed(&world, "bia", "main").is_none(), "bia's team has a rule only for small");
    assert_eq!(routed(&world, "bia", "small").and_then(|routing| routing.rule).as_deref(), Some("small"));
    assert!(routed(&world, "caio", "main").is_none(), "no rule leaves the run as before");
    let only = book(vec![rule("mine", json!([{ "field": "person", "values": ["ana"] }]), &[&personal])]);
    assert_eq!(send(&world, &boss, Method::PUT, "/api/ai/routing", Some(only)).await.0, 200);
    let refused = routed(&world, "ana", "main").expect("matched");
    assert!(refused.refused(), "{refused:?}");
    let label = |reference: &str| world.client.ai_account_label(reference);
    let said = domain::routing_rules::refusal(&refused, domain::Language::English, &label);
    assert!(said.contains("Rule mine") && said.contains("a@x.io"), "{said}");
}
