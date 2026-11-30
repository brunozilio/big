#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use domain::principal::{Principal, UserId};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::World;
use tower::ServiceExt;

fn signed(world: &World, login: &str, email: &str) -> String {
    let person = Principal { user: UserId(format!("u-{login}")), email: email.into(), name: String::new() };
    let person = world.store.ensure_user(&person, 0).expect("user");
    let token = format!("token-{login}");
    let hashed = platform::crypto::hex(&platform::crypto::sha256(token.as_bytes()));
    world.store.open_session(&hashed, &person.user, 0, i64::MAX).expect("session");
    format!("{}_session={token}", brand::COMMAND.replace('-', "_"))
}

async fn send(world: &World, cookie: &str, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(path).header("host", "127.0.0.1:7999").header("cookie", cookie);
    let request = match body {
        Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    };
    let response = world.router.clone().oneshot(request.expect("request")).await.expect("response");
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn shared_world() -> World {
    server::force_auth_mode(server::AuthMode::Shared);
    World::new().await
}

fn member() -> String {
    brand::access::DEFAULT_ROLE.get().to_owned()
}

fn author() -> String {
    brand::section("roles")
        .iter()
        .find(|(_, grants)| grants.contains("author") && !grants.contains("admin"))
        .map(|(name, _)| (*name).to_owned())
        .expect("a role that edits content")
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_in_the_use_group_runs_workflows_but_does_not_edit_content() {
    let world = shared_world().await;
    let ana = signed(&world, "ana", "ana@example.com");
    world.store.set_roles(&UserId("u-ana".into()), "sso", &[member()]).expect("roles");
    let (_, me) = send(&world, &ana, Method::GET, "/api/auth/me", None).await;
    assert_eq!(me["roles"], json!([member()]), "{me}");
    assert_eq!(me["grants"], json!(["use"]), "{me}");
    assert_eq!(me["admin"], false);
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(&world, &ana, Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let saved = json!({ "kind": "agent", "name": "dev", "text": "x" });
    let (status, body) = send(&world, &ana, Method::PUT, "/api/library/item", Some(saved)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "role_denied");
    let (status, _) = send(&world, &ana, Method::GET, "/api/library", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    world.store.set_roles(&UserId("u-ana".into()), "assigned", &[author()]).expect("author");
    let (status, body) = send(&world, &ana, Method::GET, "/api/library", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = send(&world, &ana, Method::PUT, "/api/permissions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_administrator_gives_a_declared_role_to_a_person() {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join("setup.token");
    std::fs::write(&file, "a-setup-token-long-enough\n").expect("token");
    server::force_setup_file(file.to_str().expect("path"));
    let world = shared_world().await;
    let claim = json!({ "token": "a-setup-token-long-enough", "login": "boss", "password": "a long secret" });
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/setup")
        .header("host", "127.0.0.1:7999")
        .header("content-type", "application/json")
        .body(Body::from(claim.to_string()))
        .expect("request");
    assert_eq!(world.router.clone().oneshot(request).await.expect("response").status(), StatusCode::OK);
    let boss = signed(&world, "boss", "boss");
    let bia = signed(&world, "bia", "bia@example.com");
    let (_, roles) = send(&world, &boss, Method::GET, "/api/admin/roles", None).await;
    assert_eq!(roles["defaultRole"], member(), "{roles}");
    let wrong = json!({ "roles": ["ghost"] });
    let (status, _) = send(&world, &boss, Method::PUT, "/api/admin/people/u-bia/roles", Some(wrong)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let given = json!({ "roles": [author()] });
    let (status, _) = send(&world, &bia, Method::PUT, "/api/admin/people/u-bia/roles", Some(given.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = send(&world, &boss, Method::PUT, "/api/admin/people/u-bia/roles", Some(given)).await;
    assert!(status.is_success(), "{body}");
    let (_, bia_row) = send(&world, &boss, Method::GET, "/api/admin/directory/people/u-bia", None).await;
    assert_eq!(bia_row["standing"]["assigned"], json!([author()]), "{bia_row}");
    assert_eq!(bia_row["standing"]["admin"], false);
    let (_, page) = send(&world, &boss, Method::GET, "/api/admin/directory/people?q=boss", None).await;
    let boss_id = page["items"][0]["id"].as_str().expect("boss is listed");
    let (_, boss_row) = send(&world, &boss, Method::GET, &format!("/api/admin/directory/people/{boss_id}"), None).await;
    assert_eq!(boss_row["standing"]["admin"], true, "{boss_row}");
    let (status, _) = send(&world, &bia, Method::GET, "/api/library", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_from_sso_keeps_the_role_and_the_password_of_the_identity_provider() {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join("setup.token");
    std::fs::write(&file, "a-setup-token-long-enough\n").expect("token");
    server::force_setup_file(file.to_str().expect("path"));
    let world = shared_world().await;
    let claim = json!({ "token": "a-setup-token-long-enough", "login": "boss", "password": "a long secret" });
    let (status, body) = send(&world, "", Method::POST, "/api/auth/setup", Some(claim)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let boss = signed(&world, "boss", "boss");
    let caio = signed(&world, "caio", "caio@example.com");
    let user = UserId("u-caio".into());
    world.store.mark_external(&user).expect("external");
    world.store.set_roles(&user, "sso", &[member()]).expect("sso");
    let given = json!({ "roles": [author()] });
    let (status, body) = send(&world, &boss, Method::PUT, "/api/admin/people/u-caio/roles", Some(given)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let reset = json!({ "password": "another long secret" });
    let (status, body) = send(&world, &boss, Method::PUT, "/api/admin/people/u-caio/password", Some(reset)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let held = world.store.roles_of(&user).expect("roles");
    assert!(held.iter().all(|role| role.source == "sso"), "{held:?}");
    assert!(world.store.password_of(&user).expect("password").is_none());
    for path in ["audit", "audit/export", "audit/facets", "audit/verify", "roles"] {
        let path = format!("/api/admin/{path}");
        let (status, body) = send(&world, &caio, Method::GET, &path, None).await;
        assert_eq!((status, &body["error"]["code"]), (StatusCode::FORBIDDEN, &json!("admin_only")), "{path}");
        let (status, _) = send(&world, &boss, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}");
    }
    let purge = json!({ "shelf": { "scope": "global" }, "edit": { "op": "purge_source", "source": "Mail" } });
    let (status, _) = send(&world, &caio, Method::POST, "/api/memories", Some(purge)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_without_use_answers_nothing_and_pairs_no_browser_but_keeps_its_own_look() {
    let world = shared_world().await;
    let eva = signed(&world, "eva", "eva@example.com");
    world.store.set_roles(&UserId("u-eva".into()), "assigned", &["viewer".to_owned()]).expect("viewer");
    let (_, me) = send(&world, &eva, Method::GET, "/api/auth/me", None).await;
    assert_eq!(me["grants"], json!([]), "{me}");
    let answer = json!({ "item": "i-1", "step": "review", "value": {} });
    let (status, body) = send(&world, &eva, Method::POST, "/api/inbox/respond", Some(answer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "role_denied");
    let (status, _) = send(&world, &eva, Method::POST, "/api/browser/pairing", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&world, &eva, Method::DELETE, "/api/browser/devices/d-1", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&world, &eva, Method::GET, "/api/inbox", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&world, &eva, Method::PUT, "/api/branding", Some(json!({ "theme": "dark" }))).await;
    assert_eq!(status, StatusCode::OK);
    let rui = signed(&world, "rui", "rui@example.com");
    let (status, body) = send(&world, &rui, Method::POST, "/api/browser/pairing", Some(json!({}))).await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_given_by_hand_stops_counting_once_the_person_comes_from_sso() {
    let world = shared_world().await;
    let duda = signed(&world, "duda", "duda@example.com");
    let user = UserId("u-duda".into());
    world.store.set_roles(&user, "assigned", &["admin".to_owned(), author()]).expect("by hand");
    let (_, me) = send(&world, &duda, Method::GET, "/api/auth/me", None).await;
    assert_eq!(me["admin"], true, "{me}");
    world.store.mark_external(&user).expect("external");
    world.store.set_roles(&user, "sso", &[member()]).expect("sso");
    let (_, me) = send(&world, &duda, Method::GET, "/api/auth/me", None).await;
    assert_eq!((&me["roles"], &me["admin"]), (&json!([member()]), &json!(false)), "{me}");
    for path in ["/api/library", "/api/admin/audit"] {
        let (status, body) = send(&world, &duda, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} {body}");
    }
    world.store.set_roles(&user, "sso", &[]).expect("no group");
    let (_, me) = send(&world, &duda, Method::GET, "/api/auth/me", None).await;
    assert_eq!(me["roles"], json!([member()]), "{me}");
    world.store.set_roles(&user, "sso", &[author()]).expect("sso");
    let (status, _) = send(&world, &duda, Method::GET, "/api/library", None).await;
    assert_eq!(status, StatusCode::OK);
}
