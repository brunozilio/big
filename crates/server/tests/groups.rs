#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::Method;
use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use store::ConnectionRecord;
use store::ownership::CONNECTION;
use support::World;
use tower::ServiceExt;

fn signed(world: &World, user: &str) -> String {
    let person = Principal { user: UserId(user.into()), email: format!("{user}@example.com"), name: String::new() };
    world.store.ensure_user(&person, 0).expect("user");
    let token = format!("token-{user}");
    let hashed = platform::crypto::hex(&platform::crypto::sha256(token.as_bytes()));
    world.store.open_session(&hashed, &person.user, 0, i64::MAX).expect("session");
    format!("{}_session={token}", brand::COMMAND.replace('-', "_"))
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

fn connection(id: &str) -> ConnectionRecord {
    ConnectionRecord {
        id: id.to_owned(),
        provider: "board".to_owned(),
        label: id.to_owned(),
        account: None,
        capabilities: Vec::new(),
        settings: json!({}),
    }
}

async fn group_world() -> World {
    server::force_auth_mode(server::AuthMode::Shared);
    World::new().await
}

fn administrator(world: &World, user: &str) -> String {
    let cookie = signed(world, user);
    world.store.set_roles(&UserId(user.into()), "assigned", &["admin".to_owned()]).expect("admin");
    cookie
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_creates_groups_and_a_lead_manages_only_its_own() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    let (status, _) = send(&world, &ana, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "A" }))).await;
    assert_eq!(status, 403);
    let (status, created) =
        send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "Grupo A" }))).await;
    assert_eq!(status, 200, "{created}");
    let lead = "/api/groups/a/members/ana";
    let (status, _) = send(&world, &boss, Method::PUT, lead, Some(json!({ "role": "lead" }))).await;
    assert_eq!(status, 200);
    let (status, _) =
        send(&world, &ana, Method::PUT, "/api/groups/a/members/bia", Some(json!({ "role": "member" }))).await;
    assert_eq!(status, 200);
    let (status, _) =
        send(&world, &bia, Method::PUT, "/api/groups/a/members/bia", Some(json!({ "role": "lead" }))).await;
    assert_eq!(status, 403);
    let (status, _) = send(&world, &signed(&world, "caio"), Method::GET, "/api/groups", None).await;
    assert_eq!(status, 405, "no one lists every group at once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_connection_is_seen_by_its_members_and_hidden_from_the_others() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "A" }))).await;
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Member).expect("member");
    world.store.save_connection(&connection("board-a")).expect("saved");
    world.store.set_owner(CONNECTION, "board-a", "group:a").expect("owned by the group");
    let (_, mine) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    assert!(mine.to_string().contains("board-a"), "{mine}");
    let (_, theirs) = send(&world, &bia, Method::GET, "/api/connections", None).await;
    assert!(!theirs.to_string().contains("board-a"), "{theirs}");
    let (status, _) = send(&world, &bia, Method::DELETE, "/api/connections/board-a", None).await;
    assert_eq!(status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_entered_to_connect_is_told_to_its_owner_and_not_to_the_other_members() {
    let world = group_world().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "A" }))).await;
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Member).expect("member");
    for (id, owner) in [("own", "ana"), ("shared", "group:a")] {
        let settings = json!({ "site": "eu.test", "token": "k1" });
        let record = ConnectionRecord { provider: "web".to_owned(), settings, ..connection(id) };
        world.store.save_connection(&record).expect("saved");
        world.store.set_owner(CONNECTION, id, owner).expect("owned");
    }
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let fields = |id: &str| {
        let held = listed["connections"].as_array().into_iter().flatten().find(|held| held["id"] == id);
        held.map(|held| held["fields"].clone())
    };
    assert_eq!(fields("own"), Some(json!({ "site": "eu.test" })), "{listed}");
    assert_eq!(fields("shared"), Some(Value::Null), "{listed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_connection_is_reconnected_in_place_by_who_manages_the_group() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    let caio = signed(&world, "caio");
    send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "A" }))).await;
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Lead).expect("lead");
    world.store.set_member("a", &UserId("bia".into()), GroupRole::Member).expect("member");
    let settings = json!({ "site": "eu.test" });
    let record = ConnectionRecord { provider: "web".to_owned(), settings, ..connection("shared") };
    world.store.save_connection(&record).expect("saved");
    world.store.set_owner(CONNECTION, "shared", "group:a").expect("owned");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let held = listed["connections"].as_array().into_iter().flatten().find(|held| held["id"] == "shared");
    assert_eq!(held.map(|held| &held["fields"]), Some(&json!({ "site": "eu.test" })), "{listed}");
    let path = "/api/connections/web/start";
    let body = json!({ "fields": { "token": "t2", "site": "us.test" }, "method": "api_token", "connection": "shared" });
    assert_eq!(send(&world, &bia, Method::POST, path, Some(body.clone())).await.0, 403, "a member does not manage it");
    assert_eq!(send(&world, &caio, Method::POST, path, Some(body.clone())).await.0, 404, "an outsider does not see it");
    let (status, started) = send(&world, &ana, Method::POST, path, Some(body)).await;
    assert_eq!(status, 200, "{started}");
    let flow = json!({ "flow": started["flow"] });
    let (_, done) = send(&world, &ana, Method::POST, "/api/connections/device/poll", Some(flow)).await;
    assert_eq!((&done["connection"]["id"], &done["connection"]["label"]), (&json!("shared"), &json!("us.test")), "{done}");
    assert_eq!(world.store.owner_of(CONNECTION, "shared").expect("owner"), "group:a");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_account_runs_with_the_owner_it_is_given_and_only_an_administrator_sets_it() {
    let world = group_world().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": "a", "name": "A" }))).await;
    let body = json!({ "key": "service:workflow:default", "owner": "group:a" });
    let (status, _) = send(&world, &ana, Method::PUT, "/api/admin/service-accounts", Some(body.clone())).await;
    assert_eq!(status, 403);
    let (status, _) = send(&world, &boss, Method::PUT, "/api/admin/service-accounts", Some(body)).await;
    assert_eq!(status, 204);
    assert_eq!(world.store.service_owner("service:workflow:default").expect("read"), Some("group:a".to_owned()));
    let (status, _) = send(
        &world,
        &boss,
        Method::PUT,
        "/api/admin/service-accounts",
        Some(json!({ "key": "service:workflow:default", "owner": "service:agent:dev" })),
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_memory_written_by_a_person_is_seen_by_that_person_only() {
    let world = group_world().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    let remembered = json!({
        "shelf": { "scope": "global" },
        "edit": { "op": "remember", "kind": "semantic", "text": "a memória do boss", "tags": [] }
    });
    let (status, _) = send(&world, &boss, Method::POST, "/api/memories", Some(remembered)).await;
    assert_eq!(status, 200);
    let (_, mine) = send(&world, &boss, Method::GET, "/api/memories", None).await;
    assert!(mine.to_string().contains("a memória do boss"), "{mine}");
    let (_, theirs) = send(&world, &ana, Method::GET, "/api/memories", None).await;
    assert!(!theirs.to_string().contains("a memória do boss"), "{theirs}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_lets_another_group_see_the_connections_until_it_is_revoked() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    for group in ["a", "b"] {
        send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": group, "name": group }))).await;
    }
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Lead).expect("ana leads a");
    world.store.set_member("b", &UserId("bia".into()), GroupRole::Member).expect("bia in b");
    world.store.save_connection(&connection("board-a")).expect("saved");
    world.store.set_owner(CONNECTION, "board-a", "group:a").expect("owned by a");
    let (_, before) = send(&world, &bia, Method::GET, "/api/connections", None).await;
    assert!(!before.to_string().contains("board-a"), "{before}");
    let (status, _) = send(&world, &bia, Method::PUT, "/api/groups/a/grants/b", None).await;
    assert_eq!(status, 403, "only a lead of the owner grants");
    let (status, granted) = send(&world, &ana, Method::PUT, "/api/groups/a/grants/b", None).await;
    assert_eq!(status, 200, "{granted}");
    let (_, after) = send(&world, &bia, Method::GET, "/api/connections", None).await;
    assert!(after.to_string().contains("board-a"), "{after}");
    let (status, _) = send(&world, &ana, Method::DELETE, "/api/groups/a/grants/b", None).await;
    assert_eq!(status, 204);
    let (_, revoked) = send(&world, &bia, Method::GET, "/api/connections", None).await;
    assert!(!revoked.to_string().contains("board-a"), "{revoked}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_of_a_group_is_hidden_from_the_other_group_and_refused_on_action() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    for group in ["a", "b"] {
        send(&world, &boss, Method::POST, "/api/groups", Some(json!({ "id": group, "name": group }))).await;
    }
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Lead).expect("ana leads a");
    world.store.set_member("b", &UserId("bia".into()), GroupRole::Lead).expect("bia leads b");
    let account = json!({ "key": "service:workflow:default", "owner": "group:a" });
    send(&world, &boss, Method::PUT, "/api/admin/service-accounts", Some(account)).await;
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(&world, &ana, Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, 200, "{item}");
    let id = item["id"].as_str().expect("id").to_owned();
    let (status, _) = send(&world, &ana, Method::GET, &format!("/api/items/{id}/usage"), None).await;
    assert_eq!(status, 200, "the group sees its item");
    let (status, _) = send(&world, &bia, Method::GET, &format!("/api/items/{id}/usage"), None).await;
    assert_eq!(status, 404, "the other group does not read it");
    let (status, _) = send(&world, &bia, Method::POST, &format!("/api/items/{id}/rerun"), None).await;
    assert_eq!(status, 404, "the other group cannot act on it");
    let (_, mine) = send(&world, &ana, Method::GET, "/api/items", None).await;
    assert!(mine.to_string().contains(&id), "{mine}");
    let (_, listed) = send(&world, &bia, Method::GET, "/api/items", None).await;
    assert!(!listed.to_string().contains(&id), "{listed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_a_connection_is_a_service_credential_of_the_organization() {
    let world = group_world().await;
    let ana = administrator(&world, "ana");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let providers = listed["providers"].as_array().cloned().unwrap_or_default();
    let web = providers.iter().find(|provider| provider["key"] == "web").cloned().unwrap_or_default();
    assert_eq!((web["signIn"].as_str(), web["method"].as_str()), (Some("token"), Some("api_token")), "{web}");
    assert_eq!(web["label"], "Usar API token");
    let others: Vec<&str> =
        web["alternatives"].as_array().into_iter().flatten().filter_map(|way| way["key"].as_str()).collect();
    assert_eq!(others, ["service_login"], "{web}");
    assert!(!providers.iter().any(|provider| provider["key"] == "fake"), "{listed}");
    let start = |method: Option<&str>, owner: Option<&str>| json!({ "fields": { "token": "zt-1" }, "method": method, "owner": owner });
    let path = "/api/connections/web/start";
    let (status, refused) = send(&world, &ana, Method::POST, path, Some(start(None, Some("org")))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (403, Some("sign_in_not_allowed")), "{refused}");
    let (status, personal) = send(&world, &ana, Method::POST, path, Some(start(Some("api_token"), None))).await;
    assert_eq!((status, personal["error"]["code"].as_str()), (403, Some("personal_accounts_denied")), "{personal}");
    let (status, started) = send(&world, &ana, Method::POST, path, Some(start(Some("api_token"), Some("org")))).await;
    assert_eq!((status, started["kind"].as_str()), (200, Some("token")), "{started}");
    let polled = json!({ "flow": started["flow"] });
    let (_, done) = send(&world, &ana, Method::POST, "/api/connections/device/poll", Some(polled)).await;
    let id = done["connection"]["id"].as_str().unwrap_or_default().to_owned();
    assert_eq!(done["state"], "done", "{done}");
    let owner = world.store.owner_of(store::ownership::CONNECTION, &id).expect("owner");
    assert_eq!(owner, "org");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_an_ai_provider_connects_only_with_a_service_key_set_up_by_an_admin() {
    agent_engine::providers::install_fixtures();
    let world = group_world().await;
    let ana = administrator(&world, "ana");
    let bia = signed(&world, "bia");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let providers = listed["providers"].as_array().cloned().unwrap_or_default();
    let other = providers.iter().find(|provider| provider["key"] == "other-sub").cloned().unwrap_or_default();
    assert_eq!((other["signIn"].as_str(), other["method"].as_str()), (Some("token"), Some("api_key")), "{other}");
    assert_eq!(other["fields"][0]["name"], "key", "{other}");
    assert_eq!(other["alternatives"], json!([]), "{other}");
    assert!(!providers.iter().any(|provider| provider["key"] == "reseller-sub"), "{listed}");
    for keyed in ["maker-sub", "other-sub"] {
        let found = providers.iter().find(|provider| provider["key"] == keyed).cloned().unwrap_or_default();
        let main = (found["signIn"].as_str(), found["method"].as_str());
        assert_eq!(main, (Some("token"), Some("api_key")), "{keyed}: {found}");
        assert_eq!(found["alternatives"], json!([]), "{keyed}: {found}");
    }
    let start = |method: Option<&str>| json!({ "fields": { "key": "key-1" }, "method": method });
    let path = "/api/connections/other-sub/start";
    let (status, refused) = send(&world, &ana, Method::POST, path, Some(start(None))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (403, Some("sign_in_not_allowed")), "{refused}");
    let maker = "/api/connections/maker-sub/start";
    let (status, refused) = send(&world, &ana, Method::POST, maker, Some(json!({ "fields": {} }))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (403, Some("sign_in_not_allowed")), "{refused}");
    let (status, _) = send(&world, &bia, Method::POST, path, Some(start(Some("api_key")))).await;
    assert_eq!(status, 403, "only an administrator sets up the organization's AI keys");
    let (status, started) = send(&world, &ana, Method::POST, path, Some(start(Some("api_key")))).await;
    assert_eq!((status, started["kind"].as_str()), (200, Some("token")), "{started}");
    let polled = json!({ "flow": started["flow"] });
    let (_, done) = send(&world, &ana, Method::POST, "/api/connections/device/poll", Some(polled)).await;
    assert_eq!(done["state"], "done", "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_a_person_s_ai_subscription_already_kept_is_flagged_and_not_used() {
    agent_engine::providers::install_fixtures();
    let world = group_world().await;
    let ana = administrator(&world, "ana");
    let maker = domain::ModelProvider::new("maker-sub");
    let tokens = json!({ "auth": { "access_token": "a", "refresh_token": "r" } }).to_string();
    world.client.connect_provider(maker, None, json!({ "key": tokens })).expect("a subscription kept before");
    let start = json!({ "fields": { "key": "key-1" }, "method": "api_key" });
    let path = "/api/connections/maker-sub/start";
    let (status, started) = send(&world, &ana, Method::POST, path, Some(start)).await;
    assert_eq!(status, 200, "{started}");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let connections = listed["connections"].as_array().cloned().unwrap_or_default();
    let ai: Vec<&Value> = connections.iter().filter(|connection| connection["provider"] == "maker-sub").collect();
    let statuses: Vec<&str> = ai.iter().filter_map(|connection| connection["status"].as_str()).collect();
    assert_eq!(statuses, ["blocked", "ok"], "{listed}");
    let reason = ai[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("service credential") || reason.contains("credencial de serviço"), "{reason}");
    assert!(ai[1].get("reason").is_none(), "{listed}");
}

#[derive(Debug)]
struct Declared(&'static str, bool);

#[async_trait::async_trait]
impl connectors::Provider for Declared {
    fn descriptor(&self) -> connectors::ProviderDescriptor {
        let mut descriptor = connectors::Provider::descriptor(&support::Picky);
        descriptor.key = domain::connection::ProviderKey::from(self.0);
        descriptor.name = self.0.into();
        descriptor.auth = connectors::AuthSpec::Loopback(connectors::Loopback::new(support::WebSignIn));
        descriptor
    }

    fn shared(&self) -> bool {
        self.1
    }

    async fn call(
        &self,
        _: &dyn connectors::Http,
        _: &connectors::Credentials,
        _: &str,
        _: &Value,
        _: &str,
    ) -> Result<Value, connectors::ActionError> {
        Ok(json!({}))
    }

    async fn accounts(
        &self,
        _: &dyn connectors::Http,
        _: &connectors::Credentials,
    ) -> Result<Vec<connectors::AccountOption>, connectors::ActionError> {
        Ok(Vec::new())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_a_personal_sign_in_the_connector_declares_shared_stays_offered() {
    server::force_auth_mode(server::AuthMode::Shared);
    let providers: Vec<std::sync::Arc<dyn connectors::Provider>> =
        vec![std::sync::Arc::new(Declared("pairing", true)), std::sync::Arc::new(Declared("lonely", false))];
    let world = World::equipped(support::Extra { providers, ..support::Extra::default() }).await;
    let ana = administrator(&world, "ana");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let providers = listed["providers"].as_array().cloned().unwrap_or_default();
    let pairing = providers.iter().find(|provider| provider["key"] == "pairing").cloned().unwrap_or_default();
    assert_eq!(pairing["signIn"].as_str(), Some("oauth"), "{listed}");
    assert!(!providers.iter().any(|provider| provider["key"] == "lonely"), "{listed}");
    let start = json!({ "fields": {}, "owner": "org" });
    let (_, refused) = send(&world, &ana, Method::POST, "/api/connections/lonely/start", Some(start.clone())).await;
    assert_eq!(refused["error"]["code"].as_str(), Some("sign_in_not_allowed"), "{refused}");
    let (_, started) = send(&world, &ana, Method::POST, "/api/connections/pairing/start", Some(start)).await;
    assert_ne!(started["error"]["code"].as_str(), Some("sign_in_not_allowed"), "{started}");
}

const PAIRED: &str = r#"
export function provider() { return { id: "paired-subscription", name: "Paired", access: "browser" }; }
const fields = [{ name: "key", label: "Key", kind: "text", secret: true }];
export const ways = () => [
  { key: "paired", label: "Paired", holder: "person", shared: true, fields },
  { key: "personal", label: "Personal", holder: "person", fields },
];
export const connect = ({ method, fields }) => ({ api_key: `${method}:${fields.key}`, auth: { access_token: "t" } });
"#;

fn install_paired() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("root");
    let folder = root.path().join("providers/paired");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("index.ts"), PAIRED).expect("provider");
    agent_engine::providers::install_scripted(root.path(), "providers/paired/index.ts").expect("installed");
    root
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_a_personal_ai_way_the_provider_declares_shared_stays_offered() {
    let _root = install_paired();
    let world = group_world().await;
    let ana = administrator(&world, "ana");
    let (_, listed) = send(&world, &ana, Method::GET, "/api/connections", None).await;
    let providers = listed["providers"].as_array().cloned().unwrap_or_default();
    let paired =
        providers.iter().find(|provider| provider["key"] == "paired-subscription").cloned().unwrap_or_default();
    assert_eq!((paired["signIn"].as_str(), paired["method"].as_str()), (Some("token"), Some("paired")), "{listed}");
    assert_eq!(paired["alternatives"], json!([]), "{paired}");
    let start = |method: &str| json!({ "fields": { "key": "k" }, "method": method });
    let path = "/api/connections/paired-subscription/start";
    let (status, refused) = send(&world, &ana, Method::POST, path, Some(start("personal"))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (403, Some("sign_in_not_allowed")), "{refused}");
    let (status, refused) = send(&world, &ana, Method::POST, path, Some(json!({ "fields": {} }))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (403, Some("sign_in_not_allowed")), "{refused}");
    let (status, started) = send(&world, &ana, Method::POST, path, Some(start("paired"))).await;
    assert_eq!((status, started["kind"].as_str()), (200, Some("token")), "{started}");
    let polled = json!({ "flow": started["flow"] });
    let (_, done) = send(&world, &ana, Method::POST, "/api/connections/device/poll", Some(polled)).await;
    assert_eq!(done["state"], "done", "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_shared_mode_only_an_administrator_writes_the_directory_and_who_signs_in_is_its_entry() {
    let world = group_world().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    let new_person = json!({ "name": "Caio", "email": "caio@example.com" });
    let (status, _) = send(&world, &ana, Method::POST, "/api/admin/directory/people", Some(new_person.clone())).await;
    assert_eq!(status, 403);
    let (status, _) =
        send(&world, &ana, Method::POST, "/api/admin/directory/groups", Some(json!({ "name": "X" }))).await;
    assert_eq!(status, 403);
    for path in ["people", "groups", "people/ana"] {
        let (status, _) = send(&world, &ana, Method::GET, &format!("/api/admin/directory/{path}"), None).await;
        assert_eq!(status, 403, "{path} is read by administrators only");
    }
    let (status, made) = send(&world, &boss, Method::POST, "/api/admin/directory/people", Some(new_person)).await;
    assert_eq!(status, 200, "{made}");
    let (_, page) = send(&world, &boss, Method::GET, "/api/admin/directory/people", None).await;
    let listed = page["items"].as_array().cloned().unwrap_or_default();
    assert!(listed.iter().any(|person| person["email"] == "ana@example.com"), "{page}");
    assert!(!listed.iter().any(|person| person["id"] == "local"), "{page}");
    let caio = Principal { user: UserId("other".into()), email: "caio@example.com".into(), name: String::new() };
    let signed_in = world.store.ensure_user(&caio, 1).expect("signed in");
    assert_eq!(signed_in.name, "Caio");
    assert!(signed_in.user.as_str().starts_with("u-"), "{signed_in:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_of_the_external_directory_gets_no_password_from_anyone_while_a_local_one_does() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    world.store.mark_external(&UserId("ana".into())).expect("ana came from sso");
    let wanted = json!({ "password": "a long secret" });
    let (status, said) = send(&world, &boss, Method::PUT, "/api/admin/people/ana/password", Some(wanted.clone())).await;
    assert_eq!(status, 400, "{said}");
    let own = json!({ "current": "", "password": "a long secret" });
    let (status, said) = send(&world, &ana, Method::PUT, "/api/account/password", Some(own.clone())).await;
    assert_eq!(status, 400, "{said}");
    assert!(world.store.password_of(&UserId("ana".into())).expect("read").is_none());
    let (status, _) = send(&world, &bia, Method::PUT, "/api/account/password", Some(own)).await;
    assert_eq!(status, 204);
    let (status, _) = send(&world, &boss, Method::PUT, "/api/admin/people/bia/password", Some(wanted)).await;
    assert_eq!(status, 204);
    assert!(world.store.password_of(&UserId("bia".into())).expect("read").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn service_accounts_say_the_name_of_their_owner() {
    let world = group_world().await;
    let (boss, ana) = (administrator(&world, "boss"), signed(&world, "ana"));
    world.store.create_group("a", "Grupo A").expect("group");
    world.store.set_service_owner("service:workflow:x", "group:a").expect("owned");
    world.store.set_service_owner("service:workflow:y", "org").expect("owned");
    let path = "/api/admin/service-accounts";
    assert_eq!(send(&world, &ana, Method::GET, path, None).await.0, 403);
    let (_, listed) = send(&world, &boss, Method::GET, path, None).await;
    let find = |key: &str| listed.as_array().and_then(|all| all.iter().find(|found| found["key"] == key)).cloned();
    let named = json!({ "key": "service:workflow:x", "owner": "group:a", "ownerName": "Grupo A" });
    assert_eq!(find("service:workflow:x"), Some(named), "{listed}");
    assert_eq!(find("service:workflow:y").expect("y")["ownerName"], Value::Null, "{listed}");
}

async fn entered(world: &World, login: &str) -> (u16, Value) {
    let body = json!({ "login": login, "password": "a long secret" });
    send(world, "", Method::POST, "/api/auth/password", Some(body)).await
}

async fn with_passwords() -> (World, String) {
    let world = group_world().await;
    let open = signed(&world, "ana");
    signed(&world, "bia");
    for user in ["ana", "bia"] {
        let hash = platform::password::hash("a long secret").expect("hash");
        world.store.set_password(&UserId(user.into()), &hash, 1).expect("password");
    }
    world.store.mark_external(&UserId("ana".into())).expect("external");
    (world, open)
}

#[tokio::test(flavor = "multi_thread")]
async fn who_comes_from_the_external_directory_is_refused_like_a_wrong_password_and_its_open_session_stays() {
    let (world, open) = with_passwords().await;
    let (status, refused) = entered(&world, "ana@example.com").await;
    let wrong = json!({ "login": "bia@example.com", "password": "not this one" });
    let (wrong_status, wrong) = send(&world, "", Method::POST, "/api/auth/password", Some(wrong)).await;
    let unknown = entered(&world, "nobody@example.com").await;
    assert_eq!((status, &refused), (wrong_status, &wrong), "nothing tells who is in the external directory");
    assert_eq!((status, &refused), (unknown.0, &unknown.1));
    assert_eq!(send(&world, &open, Method::GET, "/api/auth/me", None).await.0, 200, "an open session stays");
    assert_eq!(entered(&world, "bia@example.com").await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_claimed_at_the_installation_keeps_a_way_in_when_the_external_directory_is_down() {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join("setup.token");
    std::fs::write(&file, "a-setup-token-for-this-test").expect("token");
    server::force_setup_file(&file.to_string_lossy());
    let world = group_world().await;
    let claim = json!({ "token": "a-setup-token-for-this-test", "login": "chief", "password": "a long secret" });
    let (status, claimed) = send(&world, "", Method::POST, "/api/auth/setup", Some(claim)).await;
    assert_eq!(status, 200, "{claimed}");
    let chief = world.store.user_by_email("chief").expect("read").expect("chief");
    world.store.mark_external(&chief.user).expect("external");
    assert_eq!(entered(&world, "chief").await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_installation_may_let_the_external_directory_people_use_their_password() {
    server::force_external_password(true);
    let (world, _) = with_passwords().await;
    assert_eq!(entered(&world, "ana@example.com").await.0, 200);
}

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[tokio::test(flavor = "multi_thread")]
async fn the_logo_of_a_group_is_set_by_an_administrator_and_shown_only_to_its_members() {
    let world = group_world().await;
    let (boss, ana, bia) = (administrator(&world, "boss"), signed(&world, "ana"), signed(&world, "bia"));
    world.store.create_group("a", "A").expect("group");
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Member).expect("member");
    let path = "/api/admin/directory/groups/a/logo";
    let (status, _) = send(&world, &ana, Method::PUT, path, Some(json!({ "logo": PNG }))).await;
    assert_eq!(status, 403);
    for bad in ["data:image/svg+xml;base64,PHN2Zy8+", "data:image/png;base64,PHN2Zy8+", "x"] {
        let (status, told) = send(&world, &boss, Method::PUT, path, Some(json!({ "logo": bad }))).await;
        assert_eq!(status, 400, "{told}");
    }
    let (status, kept) = send(&world, &boss, Method::PUT, path, Some(json!({ "logo": PNG }))).await;
    assert_eq!(status, 200, "{kept}");
    let (_, mine) = send(&world, &ana, Method::GET, "/api/me/groups", None).await;
    let logo = mine[0]["logo"].as_str().expect("logo").to_owned();
    assert_eq!((kept["logo"].as_str(), &mine[0]["manages"]), (Some(logo.as_str()), &json!(false)));
    assert_eq!(send(&world, &ana, Method::GET, &logo, None).await.0, 200);
    assert_eq!(send(&world, &bia, Method::GET, &logo, None).await.0, 404);
    let (_, gone) = send(&world, &boss, Method::PUT, path, Some(json!({ "logo": null }))).await;
    assert_eq!(gone["logo"], Value::Null);
    assert_eq!(send(&world, &ana, Method::GET, &logo, None).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_moves_only_between_groups_that_whoever_moves_it_leads() {
    let world = group_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    for group in ["a", "b"] {
        world.store.create_group(group, group).expect("group");
        world.store.set_member(group, &UserId("bia".into()), GroupRole::Lead).expect("lead");
    }
    world.store.set_member("a", &UserId("ana".into()), GroupRole::Lead).expect("lead");
    world.store.set_member("b", &UserId("ana".into()), GroupRole::Member).expect("member");
    let application = store::Application { id: "shop".into(), name: "Loja".into(), ..store::Application::default() };
    world.store.save_application(&application).expect("application");
    world.store.set_owner(store::ownership::APPLICATION, "shop", "group:a").expect("owner");
    let moved = |owner: &str| json!({ "name": "Loja", "repositories": [], "owner": owner });
    let path = "/api/applications/shop";
    assert_eq!(send(&world, &ana, Method::PUT, path, Some(moved("group:b"))).await.0, 403, "only a member there");
    let (status, told) = send(&world, &bia, Method::PUT, path, Some(moved("group:b"))).await;
    assert_eq!((status, told["inGroup"].as_str()), (200, Some("group:b")), "{told}");
    assert_eq!(send(&world, &ana, Method::PUT, path, Some(moved("group:a"))).await.0, 403, "only a member here");
    let (status, told) = send(&world, &ana, Method::PUT, path, Some(json!({ "name": "Nova", "repositories": [] }))).await;
    assert_eq!((status, told["inGroup"].as_str()), (200, Some("group:b")), "saving keeps the group: {told}");
}
