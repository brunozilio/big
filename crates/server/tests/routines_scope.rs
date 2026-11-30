#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use domain::principal::{Principal, UserId};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::World;
use tower::ServiceExt;

const REPORT: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "report", async run(ctx) { return await ctx.waitHuman([]); } });
"#;

fn with_a_report() {
    let folder = tempfile::tempdir().map(tempfile::TempDir::keep).expect("folder");
    std::fs::create_dir_all(folder.join("workflows")).expect("workflows");
    std::fs::write(folder.join("workflows/report.ts"), REPORT).expect("report");
    let _ = content::use_folder(folder);
}

fn signed(world: &World, login: &str) -> String {
    let email = format!("{login}@example.com");
    let person = Principal { user: UserId(format!("u-{login}")), email, name: String::new() };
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

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_is_seen_and_edited_only_by_its_person_and_editing_needs_use() {
    with_a_report();
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/report.ts", REPORT)], support::script()).await;
    let (ana, bia, eva) = (signed(&world, "ana"), signed(&world, "bia"), signed(&world, "eva"));
    for login in ["ana", "bia"] {
        world
            .store
            .set_roles(&UserId(format!("u-{login}")), "assigned", &[brand::access::DEFAULT_ROLE.get().to_owned()])
            .expect("roles");
    }
    world.store.set_roles(&UserId("u-eva".into()), "assigned", &["viewer".to_owned()]).expect("viewer");
    let body =
        json!({ "title": "Varredura", "workflow": "report", "cron": "0 9 * * 1", "zone": "America/Sao_Paulo" });
    let (status, made) = send(&world, &ana, Method::POST, "/api/routines", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let id = made["id"].as_str().expect("id").to_owned();
    let mut for_bia = body.clone();
    for_bia["target"] = json!({ "person": "u-bia" });
    let (status, refused) = send(&world, &ana, Method::POST, "/api/routines", Some(for_bia)).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("not_yours")));
    let mut owned_by_bia = body.clone();
    owned_by_bia["owner"] = json!("u-bia");
    assert_eq!(send(&world, &ana, Method::POST, "/api/routines", Some(owned_by_bia)).await.0, StatusCode::FORBIDDEN);
    let (_, listed) = send(&world, &bia, Method::GET, "/api/routines", None).await;
    assert_eq!(listed["routines"], json!([]), "bia does not see the routine of ana");
    let versions = format!("/api/routines/{id}/versions");
    assert_ne!(send(&world, &bia, Method::GET, &versions, None).await.0, StatusCode::OK);
    let mut edited = body.clone();
    edited["version"] = json!(1);
    let path = format!("/api/routines/{id}");
    assert_ne!(send(&world, &bia, Method::PUT, &path, Some(edited.clone())).await.0, StatusCode::OK);
    assert_ne!(send(&world, &bia, Method::DELETE, &path, None).await.0, StatusCode::OK);
    let (status, denied) = send(&world, &eva, Method::POST, "/api/routines", Some(body)).await;
    assert_eq!((status, denied["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("role_denied")));
    let (status, kept) = send(&world, &ana, Method::GET, &versions, None).await;
    assert_eq!((status, kept["versions"].as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "nothing changed it");
    let (status, second) = send(&world, &ana, Method::PUT, &path, Some(edited)).await;
    assert_eq!((status, second["version"].as_u64()), (StatusCode::OK, Some(2)), "{second}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_is_gone_or_lost_use_no_longer_runs() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/report.ts", REPORT)], support::script()).await;
    signed(&world, "ana");
    let may_run = server::may_run(std::sync::Arc::clone(&world.store));
    let role = |name: &str| world.store.set_roles(&UserId("u-ana".into()), "assigned", &[name.to_owned()]).expect("role");
    role(brand::access::DEFAULT_ROLE.get());
    assert_eq!(may_run("u-ana"), Some(true));
    role("viewer");
    assert_eq!(may_run("u-ana"), Some(false));
    assert_eq!(may_run("u-nobody"), Some(false));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_revokes_a_permission() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/report.ts", REPORT)], support::script()).await;
    let ana = signed(&world, "ana");
    let rule = json!({ "kind": "command", "value": "make" });
    let (status, _) = send(&world, &ana, Method::POST, "/api/permissions/revoke", Some(rule)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
