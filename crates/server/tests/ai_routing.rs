#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::Method;
use domain::ModelProvider;
use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;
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
    for (group, name) in [("a", "Grupo A"), ("b", "Grupo B")] {
        world.store.create_group(group, name).expect("group");
        world.store.set_member(group, &UserId("ana".into()), GroupRole::Member).expect("member");
    }
    world.client.connect_provider(KEYED, None, json!({ "key": "sk-key-0123456789aaaa" })).expect("a service key");
    let tokens = r#"{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"a@x.io"}"#;
    world.client.connect_provider(DEVICE, None, json!({ "key": tokens })).expect("a person's subscription");
    let (_, listed) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
    let of = |provider: &str| {
        let found = accounts.iter().find(|account| account["provider"] == provider);
        found.and_then(|account| account["id"].as_str()).map(str::to_owned).expect("listed")
    };
    let (key, personal) = (of("keyed"), of("device-sub"));
    Rig { world, boss, ana, key, personal }
}

fn accounts(ids: &[&str]) -> Vec<Value> {
    ids.iter().map(|id| json!({ "account": id })).collect()
}

fn rule(id: &str, when: Value, uses: &[&str]) -> Value {
    json!({ "id": id, "name": format!("Rule {id}"), "when": when, "use": accounts(uses), "model": null, "spread": "order" })
}

fn book(rules: Vec<Value>) -> Value {
    json!({ "rules": rules, "pools": [] })
}

fn field<'a>(listed: &'a Value, key: &str) -> &'a Value {
    let fields = listed["fields"].as_array().expect("fields");
    fields.iter().find(|field| field["key"] == key).expect("declared")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_over_rules_someone_else_changed_is_refused() {
    let Rig { world, boss, key, .. } = rig().await;
    let (_, seen) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    let with = |id: &str, version: &Value| {
        let mut sent = book(vec![rule(id, json!([]), &[&key])]);
        sent["version"] = version.clone();
        Some(sent)
    };
    let (status, first) = send(&world, &boss, Method::PUT, "/api/ai/routing", with("r-1", &seen["version"])).await;
    assert_eq!(status, 200, "{first}");
    let (status, late) = send(&world, &boss, Method::PUT, "/api/ai/routing", with("r-2", &seen["version"])).await;
    assert_eq!((status, &late["error"]["code"]), (409, &json!("overtaken")));
    let (_, now) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!((&now["rules"][0]["id"], &now["version"]), (&json!("r-1"), &first["version"]));
    let (status, _) = send(&world, &boss, Method::PUT, "/api/ai/routing", with("r-2", &now["version"])).await;
    assert_eq!(status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_reads_and_changes_the_ai_routing() {
    let Rig { world, boss, ana, key, .. } = rig().await;
    let saved = json!({
        "rules": [
            { "id": "r-1", "name": "", "when": [{ "field": "group", "values": ["a"] }], "use": [{ "pool": "p-1", "cap": 80, "window": "w" }],
              "model": null, "spread": "headroom" },
            { "id": "r-2", "name": "All", "when": [], "use": [{ "account": key }], "model": "keyed:big", "spread": "rotate" },
        ],
        "pools": [{ "id": "p-1", "name": "Shared", "accounts": [key] }],
    });
    assert_eq!(send(&world, &ana, Method::GET, "/api/ai/routing", None).await.0, 403);
    assert_eq!(send(&world, &ana, Method::PUT, "/api/ai/routing", Some(saved.clone())).await.0, 403);
    let (status, listed) = send(&world, &boss, Method::PUT, "/api/ai/routing", Some(saved.clone())).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!((&listed["rules"], &listed["pools"]), (&saved["rules"], &saved["pools"]));
    let keys: Vec<&str> =
        listed["fields"].as_array().into_iter().flatten().filter_map(|field| field["key"].as_str()).collect();
    for wanted in ["person", "group", "role", "application", "workflow", "provider", "agent"] {
        assert!(keys.contains(&wanted), "{wanted}: {keys:?}");
    }
    assert!(listed["fields"].as_array().into_iter().flatten().all(|field| field["label"].is_string()));
    let roles = field(&listed, "role")["values"].to_string();
    assert!(roles.contains("\"main\"") && roles.contains("\"small\""), "{roles}");
    let groups = field(&listed, "group")["values"].to_string();
    assert!(groups.contains("Grupo A") && groups.contains("Grupo B"), "{groups}");
    assert!(field(&listed, "person")["values"].to_string().contains("\"ana\""), "{listed}");
    let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
    let keyed = accounts.iter().find(|account| account["id"] == key.as_str()).expect("the key");
    assert_eq!(keyed["status"], json!("ok"), "{keyed}");
    let (_, connected) = send(&world, &boss, Method::GET, "/api/connections", None).await;
    let connections = connected["connections"].as_array().cloned().unwrap_or_default();
    for account in &accounts {
        assert!(connections.iter().any(|connection| connection["id"] == account["connection"]), "{account}");
    }
    assert!(keyed["way"].is_string() && keyed["wayLabel"].is_string(), "{keyed}");
    assert_eq!((keyed.get("usageCap"), &keyed["usage"], keyed.get("window")), (None, &Value::Null, None), "{keyed}");
    assert_eq!((&keyed["windows"], keyed["models"].is_array()), (&json!([]), true), "{keyed}");
    let device = accounts.iter().find(|account| account["provider"] == "device-sub").expect("the subscription");
    assert_eq!(device["status"], json!("blocked"), "{device}");
    assert!(device["reason"].is_string(), "{device}");
    let spreads: Vec<&str> =
        listed["spreads"].as_array().into_iter().flatten().filter_map(|spread| spread["key"].as_str()).collect();
    assert_eq!(spreads, ["order", "rotate", "headroom"]);
    assert!(listed["spreads"].as_array().into_iter().flatten().all(|spread| spread["label"].is_string()));
    let (_, again) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!((&again["rules"], &again["accounts"]), (&listed["rules"], &listed["accounts"]));
    let gone = send(&world, &boss, Method::POST, "/api/ai/routing/preview", Some(json!({ "person": "ana" }))).await;
    assert_ne!(gone.0, 200, "the preview is gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_book_naming_what_does_not_exist_is_refused_and_only_use_is_required() {
    let Rig { world, boss, key, .. } = rig().await;
    let put = |body: Value| send(&world, &boss, Method::PUT, "/api/ai/routing", Some(body));
    let (status, refused) = put(book(vec![rule("x", json!([]), &["gone-account"])])).await;
    assert_eq!(status, 400, "{refused}");
    assert!(refused.to_string().contains("gone-account"), "{refused}");
    assert_eq!(put(book(vec![rule("x", json!([]), &[])])).await.0, 400, "no account");
    let pooled = json!({ "id": "x", "name": "", "when": [], "use": [{ "pool": "none" }], "model": null, "spread": "order" });
    assert_eq!(put(book(vec![pooled])).await.0, 400, "no such pool");
    let planet = json!([{ "field": "planet", "values": ["mars"] }]);
    assert_eq!(put(book(vec![rule("x", planet, &[&key])])).await.0, 400, "no such field");
    let (status, said) = put(book(vec![rule("x", json!([{ "field": "group", "values": ["nope"] }]), &[&key])])).await;
    assert!(status == 400 && said.to_string().contains("nope"), "{said}");
    let giant = json!([{ "field": "role", "values": ["giant"] }]);
    assert_eq!(put(book(vec![rule("x", giant, &[&key])])).await.0, 400, "no such role");
    assert_eq!(put(book(vec![rule("x", json!([]), &[&key]), rule("x", json!([]), &[&key])])).await.0, 400);
    for cap in [json!(0), json!(101)] {
        let used = json!({ "id": "x", "name": "", "when": [], "use": [{ "account": key, "cap": cap }], "model": null, "spread": "order" });
        let body = book(vec![used]);
        assert_eq!(put(body).await.0, 400, "{cap}");
    }
    let pools =
        json!({ "rules": [], "pools": [{ "id": "p", "name": "", "accounts": ["gone-account"] }], "accounts": [] });
    assert_eq!(put(pools).await.0, 400);
    let empty = json!([{ "field": "group", "values": [] }]);
    assert_eq!(put(book(vec![rule("x", empty, &[&key])])).await.0, 400, "a condition needs a value");
    let nested = json!({ "rules": [], "pools": [{ "id": "p", "name": "", "accounts": [{ "pool": "q" }] }], "accounts": [] });
    assert_eq!(put(nested).await.0, 422, "pools hold account ids only");
    let bare = json!({
        "rules": [{ "id": "rule-1764400000000-1", "name": "", "when": [],
            "use": [{ "account": key, "cap": null, "window": " w " }, { "pool": "empty", "window": "" }], "model": "", "spread": "order" }],
        "pools": [{ "id": "empty", "name": "", "accounts": [] }]
    });
    let (status, saved) = put(bare).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["rules"][0]["id"], "rule-1764400000000-1", "the id made by the browser is kept");
    assert_eq!(saved["rules"][0]["use"], json!([{ "account": key, "window": "w" }, { "pool": "empty" }]));
    assert_eq!((&saved["rules"][0]["when"], &saved["rules"][0]["model"]), (&json!([]), &Value::Null));
}

fn routed(world: &World, owner: &str, role: &str) -> Option<domain::routing_rules::Routing> {
    let run = domain::routing_rules::Run { owner: Some(owner), role: Some(role), ..Default::default() };
    let facts = orchestrator::ai_routing::facts(&world.store, run);
    world.client.ai_route(&orchestrator::ai_routing::book(&world.store, Vec::new()).expect("book"), &facts)
}

#[tokio::test(flavor = "multi_thread")]
async fn matching_rules_chain_in_list_order_past_a_blocked_subscription() {
    let Rig { world, boss, key, personal, .. } = rig().await;
    let small = json!([{ "field": "role", "values": ["small"] }, { "field": "group", "values": ["a"] }]);
    let rules = book(vec![
        rule("mine", json!([{ "field": "person", "values": ["ana"] }]), &[&personal]),
        rule("group-b", json!([{ "field": "group", "values": ["b"] }]), &[&key]),
        rule("small", small, &[&key]),
    ]);
    assert_eq!(send(&world, &boss, Method::PUT, "/api/ai/routing", Some(rules)).await.0, 200);
    let ana = routed(&world, "ana", "main").expect("ana's rules");
    assert_eq!(ana.rule.as_deref(), Some("group-b"), "the person's rule had nothing usable: {ana:?}");
    assert_eq!(ana.accounts, [key]);
    assert_eq!(ana.matched, ["Rule mine", "Rule group-b"]);
    assert_eq!(ana.skipped[0].account, personal);
    signed(&world, "bia");
    world.store.set_member("a", &UserId("bia".into()), GroupRole::Member).expect("member");
    assert!(routed(&world, "bia", "main").is_none(), "bia's group has a rule only for small");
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

#[tokio::test(flavor = "multi_thread")]
async fn rules_saved_with_the_old_account_names_are_read_with_the_stable_ids() {
    use domain::routing_rules::{AiRule, Pool, RoutingBook, Use};
    let Rig { world, boss, key, .. } = rig().await;
    let accounts = world.client.ai_accounts();
    let former = accounts.iter().find(|account| account.id == key).map(|account| account.former.clone()).expect("key");
    let old = RoutingBook {
        rules: vec![AiRule { id: "o".into(), uses: vec![Use::account(&former).limited(Some(70), None)], ..AiRule::default() }],
        pools: vec![Pool { id: "p".into(), name: "P".into(), accounts: vec![former.clone()] }],
    };
    world.store.set_ai_routing(&old).expect("old names");
    let (status, listed) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["rules"][0]["use"], json!([{ "account": key, "cap": 70 }]), "{listed}");
    assert_eq!(listed["pools"][0]["accounts"], json!([key]));
    let kept = orchestrator::ai_routing::book(&world.store, Vec::new()).expect("kept");
    assert_eq!(kept.rules[0].uses, [Use::account(&key).limited(Some(70), None)], "the new names are saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn people_and_groups_are_searched_in_pages_and_a_chosen_one_keeps_its_name_off_the_first_page() {
    let Rig { world, boss, ana, key, .. } = rig().await;
    for n in 0..260 {
        world.store.create_group(&format!("z{n:03}"), &format!("Zona {n:03}")).expect("group");
    }
    let path = "/api/ai/routing/values?field=group&q=ZONA&limit=100";
    assert_eq!(send(&world, &ana, Method::GET, path, None).await.0, 403);
    let (mut ids, mut next) = (Vec::new(), String::new());
    loop {
        let (status, page) = send(&world, &boss, Method::GET, &format!("{path}&cursor={next}"), None).await;
        assert_eq!(status, 200, "{page}");
        ids.extend(page["items"].as_array().into_iter().flatten().map(|item| item["id"].to_string()));
        let Some(cursor) = page["next"].as_str() else { break };
        next = cursor.bytes().map(|byte| format!("%{byte:02X}")).collect();
    }
    let mut unique = ids.clone();
    unique.dedup();
    assert_eq!((ids.len(), unique.len()), (260, 260));
    assert_eq!(send(&world, &boss, Method::GET, "/api/ai/routing/values?field=role", None).await.0, 404);
    let when = json!([{ "field": "group", "values": ["z259"] }]);
    let put = |body: Value| send(&world, &boss, Method::PUT, "/api/ai/routing", Some(body));
    let (status, saved) = put(book(vec![rule("far", when, &[&key])])).await;
    assert_eq!(status, 200, "{saved}");
    let shown = field(&saved, "group");
    assert_eq!(shown["search"], true);
    let values = shown["values"].as_array().expect("values");
    assert!(values.len() <= 51, "only a page and what is chosen: {}", values.len());
    assert!(values.contains(&json!({ "id": "z259", "label": "Zona 259" })), "{shown}");
    assert_eq!(field(&saved, "role")["search"], false);
    let gone = json!([{ "field": "group", "values": ["z999"] }]);
    assert_eq!(put(book(vec![rule("far", gone, &[&key])])).await.0, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_stored_with_a_tier_s_old_name_follows_the_renamed_tier() {
    let folder = tempfile::tempdir().expect("folder");
    let tiers = r#"export const tiers = [{ name: "main", session: true }, { name: "chores", aliases: ["small"], purposes: ["background"] }];"#;
    let file = folder.path().join(content::declarations::MODEL_TIERS);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(file, tiers).expect("tiers");
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let Rig { world, boss, key, .. } = rig().await;
    let stored = domain::routing_rules::AiRule {
        id: "cheap".into(),
        when: vec![domain::routing_rules::Condition::new("role", &["small", "chores"])],
        uses: vec![domain::routing_rules::Use::account(&key)],
        ..Default::default()
    };
    let old = domain::routing_rules::RoutingBook { rules: vec![stored], ..Default::default() };
    world.store.set_ai_routing(&old).expect("stored before the rename");
    for role in ["chores", "small"] {
        assert_eq!(routed(&world, "ana", role).and_then(|routing| routing.rule).as_deref(), Some("cheap"), "{role}");
    }
    assert!(routed(&world, "ana", "main").is_none());
    let (_, listed) = send(&world, &boss, Method::GET, "/api/ai/routing", None).await;
    assert_eq!(listed["rules"][0]["when"], json!([{ "field": "role", "values": ["chores"] }]), "{listed}");
    let when = json!([{ "field": "role", "values": ["small"] }]);
    let (status, saved) = send(&world, &boss, Method::PUT, "/api/ai/routing", Some(book(vec![rule("x", when, &[&key])]))).await;
    assert_eq!((status, &saved["rules"][0]["when"][0]["values"]), (200, &json!(["chores"])), "{saved}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_sees_and_changes_the_models_kept_on_this_machine() {
    let Rig { world, boss, ana, .. } = rig().await;
    assert_eq!(send(&world, &ana, Method::GET, "/api/ai/locals", None).await.0, 403);
    assert_eq!(send(&world, &ana, Method::POST, "/api/ai/locals/keyed/m/resume", None).await.0, 403);
    assert_eq!(send(&world, &ana, Method::DELETE, "/api/ai/locals/keyed/m", None).await.0, 403);
    let (status, listed) = send(&world, &boss, Method::GET, "/api/ai/locals", None).await;
    assert!(status == 200 && listed["locals"].is_array(), "{listed}");
    assert_eq!(send(&world, &boss, Method::POST, "/api/ai/locals/keyed/m/resume", None).await.0, 404);
    assert_eq!(send(&world, &boss, Method::DELETE, "/api/ai/locals/keyed/m", None).await.0, 404);
}
