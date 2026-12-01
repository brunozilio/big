#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use domain::principal::{Principal, UserId};
use http_body_util::BodyExt;
use serde_json::{Value, json};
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

async fn send(
    world: &World,
    cookie: Option<&str>,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path).header("host", "127.0.0.1:7999");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = world.router.clone().oneshot(request.body(body).expect("request")).await.expect("response");
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn administrator(world: &World, user: &str) -> String {
    let cookie = signed(world, user);
    world.store.set_roles(&UserId(user.into()), "assigned", &["admin".to_owned()]).expect("admin");
    cookie
}

async fn shared_world() -> World {
    server::force_auth_mode(server::AuthMode::Shared);
    World::new().await
}

async fn shared_world_with(extra: &[(&str, &str)], script: Vec<domain::EngineEvent>) -> World {
    server::force_auth_mode(server::AuthMode::Shared);
    World::with(extra, script).await
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_session_only_the_sign_in_is_open() {
    let world = shared_world().await;
    let (status, body) = send(&world, None, Method::GET, "/api/items", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "signed_out");
    let (status, _) = send(&world, None, Method::GET, "/api/auth/methods", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&world, None, Method::GET, "/api/branding", None).await;
    assert_eq!(status, StatusCode::OK);
}

fn own_folder(world: &World, person: &str, name: &str) -> String {
    let folder = world.dir.path().join("data/workspaces").join(person).join(name);
    std::fs::create_dir_all(&folder).expect("dir");
    folder.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_names_only_folders_of_their_own_area() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let own = own_folder(&world, "ana", "loja");
    let theirs = own_folder(&world, "bia", "segredo");
    let outside = world.dir.path().join("data/links");
    std::fs::create_dir_all(&outside).expect("dir");
    let link = world.dir.path().join("data/workspaces/ana/atalho");
    std::os::unix::fs::symlink(&theirs, &link).expect("link");
    let save = async |directory: &str, path: &str, method: Method| {
        let made = json!({ "name": "Loja", "repositories": [{ "id": "r1", "directory": directory }] });
        send(&world, Some(&ana), method, path, Some(made)).await
    };
    let up = format!("{own}/../../bia/segredo");
    let (link, outside) = (link.to_string_lossy().into_owned(), outside.to_string_lossy().into_owned());
    for bad in ["/etc", "/", theirs.as_str(), up.as_str(), link.as_str(), outside.as_str(), "loja"] {
        let (status, body) = save(bad, "/api/applications", Method::POST).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    let (status, made) = save(&own, "/api/applications", Method::POST).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let path = format!("/api/applications/{}", made["id"].as_str().expect("id"));
    let (status, body) = save(&theirs, &path, Method::PUT).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_id_of_a_repository_is_never_chosen_by_who_sends_it() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let own = own_folder(&world, "ana", "loja");
    let long = "a".repeat(300);
    for id in ["../../links/x", "/etc/x", "..", "a/b", ".git", "r1", long.as_str()] {
        let made = json!({ "name": "Loja", "repositories": [{ "id": id, "directory": own }] });
        let (status, made) = send(&world, Some(&ana), Method::POST, "/api/applications", Some(made)).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let given = made["repositories"][0]["id"].as_str().expect("id").to_owned();
        assert!(given != id && store::plain_id(&given), "{id} became {given}");
        let path = format!("/api/applications/{}", made["id"].as_str().expect("id"));
        let (_, kept) = send(&world, Some(&ana), Method::PUT, &path, Some(made)).await;
        assert_eq!(kept["repositories"][0]["id"], given.as_str(), "its own id stays");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_person_sees_only_their_own_applications() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let folder = own_folder(&world, "ana", "loja");
    let made = json!({ "name": "Loja", "repositories": [{ "directory": folder }] });
    let (status, created) = send(&world, Some(&ana), Method::POST, "/api/applications", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    let (_, mine) = send(&world, Some(&ana), Method::GET, "/api/applications", None).await;
    assert_eq!(mine.as_array().map(Vec::len), Some(1), "{mine}");
    let (_, theirs) = send(&world, Some(&bia), Method::GET, "/api/applications", None).await;
    assert_eq!(theirs.as_array().map(Vec::len), Some(0), "{theirs}");
    let path = format!("/api/applications/{id}");
    let (status, _) = send(&world, Some(&bia), Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_of_the_local_install_are_not_shown_to_signed_in_people() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let (status, listed) = send(&world, Some(&ana), Method::GET, "/api/connections", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let ids: Vec<&str> =
        listed["connections"].as_array().expect("list").iter().filter_map(|c| c["id"].as_str()).collect();
    assert!(!ids.contains(&"c1"), "{listed}");
    let (status, _) = send(&world, Some(&ana), Method::DELETE, "/api/connections/c1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_for_everyone_need_an_administrator() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let (status, body) = send(&world, Some(&ana), Method::PUT, "/api/permissions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = send(&world, Some(&ana), Method::GET, "/api/fs/dirs", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_from_another_site_is_refused() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/applications")
        .header("cookie", ana)
        .header("origin", "https://evil.example")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_clones_only_https_repositories() {
    support::declare_repositories();
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let own = own_folder(&world, "ana", "loja");
    let bad = [
        "file:///etc", "/etc", "http://code.test/a", "git@code.test:a/b.git", "ssh://git@code.test/a", "https://127.0.0.1/a",
        "https://localhost:7420/a", "https://169.254.169.254/a", "https://[::1]/a", "ext::sh -c x",
    ];
    for remote in bad {
        for directory in ["", own.as_str()] {
            let made = json!({ "name": "Loja", "repositories": [{ "directory": directory, "remote": remote }] });
            let (status, body) = send(&world, Some(&ana), Method::POST, "/api/applications", Some(made)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{remote} {directory}: {body}");
        }
    }
    let listed = std::fs::read_dir(world.dir.path().join("data/workspaces/ana")).expect("area").flatten().count();
    assert_eq!(listed, 1, "nothing was cloned");
    let (status, _) = send(&world, None, Method::GET, "/api/git/credentials?url=https://x", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_lists_people_and_signs_them_out() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let (status, _) = send(&world, Some(&ana), Method::GET, "/api/admin/directory/people", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&world, Some(&ana), Method::PUT, "/api/branding", Some(json!({ "language": "es" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, mine) = send(&world, Some(&ana), Method::GET, "/api/branding", None).await;
    assert_eq!(mine["language"], "es");
    let (_, others) = send(&world, None, Method::GET, "/api/branding", None).await;
    assert_ne!(others["language"], "es");
    let (status, _) = send(&world, Some(&ana), Method::PUT, "/api/onboarding", Some(json!({ "skipped": true }))).await;
    assert_eq!(status, StatusCode::OK);
}

fn with_password(world: &World, login: &str, password: &str) -> UserId {
    let person = Principal { user: UserId(format!("u-{login}")), email: login.into(), name: String::new() };
    world.store.ensure_user(&person, 0).expect("user");
    let hash = platform::password::hash_with(password, 1_000).expect("hash");
    world.store.set_password(&person.user, &hash, 0).expect("password");
    person.user
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_signs_in_with_user_and_password_and_too_many_misses_lock_the_user() {
    let world = shared_world().await;
    with_password(&world, "bia", "a long secret");
    let sign = |login: &str, password: &str| json!({ "login": login, "password": password });
    let (status, body) =
        send(&world, None, Method::POST, "/api/auth/password", Some(sign(" BIA ", "a long secret"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["email"], "bia");
    let (status, _) =
        send(&world, None, Method::POST, "/api/auth/password", Some(sign("nobody", "a long secret"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for _ in 0..5 {
        let (status, _) = send(&world, None, Method::POST, "/api/auth/password", Some(sign("bia", "wrong one"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, body) =
        send(&world, None, Method::POST, "/api/auth/password", Some(sign("bia", "a long secret"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_changes_their_own_password_only_knowing_the_current_one() {
    let world = shared_world().await;
    let user = with_password(&world, "caio", "first secret");
    let token = "token-caio";
    let hashed = platform::crypto::hex(&platform::crypto::sha256(token.as_bytes()));
    world.store.open_session(&hashed, &user, 0, i64::MAX).expect("session");
    let cookie = format!("{}_session={token}", brand::COMMAND.replace('-', "_"));
    let change = |current: &str, password: &str| json!({ "current": current, "password": password });
    let (status, _) =
        send(&world, Some(&cookie), Method::PUT, "/api/account/password", Some(change("nope", "second secret"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) =
        send(&world, Some(&cookie), Method::PUT, "/api/account/password", Some(change("first secret", "short"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = send(
        &world,
        Some(&cookie),
        Method::PUT,
        "/api/account/password",
        Some(change("first secret", "second secret")),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let stored = world.store.password_of(&user).expect("read").expect("there");
    assert!(platform::password::matches(&stored, "second secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_adds_people_or_sets_their_password() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let added = json!({ "email": "dora", "name": "Dora", "password": "a long secret" });
    let (status, _) = send(&world, Some(&ana), Method::POST, "/api/admin/directory/people", Some(added)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let reset = json!({ "password": "a long secret" });
    let (status, _) = send(&world, Some(&ana), Method::PUT, "/api/admin/people/u-ana/password", Some(reset)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_admin_is_claimed_once_with_the_setup_token() {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join("setup.token");
    std::fs::write(&file, "a-setup-token-long-enough\n").expect("token");
    server::force_setup_file(file.to_str().expect("path"));
    let world = shared_world().await;
    let (_, methods) = send(&world, None, Method::GET, "/api/auth/methods", None).await;
    let admin = server::configured_admins().into_iter().next().unwrap_or_else(|| "boss".to_owned());
    assert_eq!(methods["setup"], true, "{methods}");
    let claim = |token: &str, login: &str| json!({ "token": token, "login": login, "password": "a long secret" });
    let (status, _) = send(&world, None, Method::POST, "/api/auth/setup", Some(claim("wrong", &admin))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) =
        send(&world, None, Method::POST, "/api/auth/setup", Some(claim("a-setup-token-long-enough", &admin))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(server::admins_now(&world.store).expect("admins").contains(&admin));
    let (_, methods) = send(&world, None, Method::GET, "/api/auth/methods", None).await;
    assert_eq!(methods["setup"], false, "{methods}");
    let (status, _) =
        send(&world, None, Method::POST, "/api/auth/setup", Some(claim("a-setup-token-long-enough", "someone-else")))
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_comes_back_to_this_computer_is_relayed_to_the_server() {
    let world = shared_world().await;
    let ana = administrator(&world, "ana");
    let start = json!({ "fields": {}, "method": "service_login", "owner": "org" });
    let (status, started) = send(&world, Some(&ana), Method::POST, "/api/connections/web/start", Some(start)).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let from = started["relay"]["from"].as_str().unwrap_or_default();
    let to = started["relay"]["to"].as_str().unwrap_or_default();
    assert!(from.starts_with("http://127.0.0.1:") && !from.contains('?'), "{started}");
    assert!(to.ends_with("/oauth/callback"), "{started}");
    assert_eq!(started["paste"], true);
}

async fn as_browser(world: &World, token: &str, method: Method, path: &str, body: &str) -> axum::response::Response {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:7999")
        .header("origin", "chrome-extension://abc")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_owned()))
        .expect("request");
    world.router.clone().oneshot(request).await.expect("response")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cloud_browser_pairs_with_a_one_time_code_and_belongs_to_whoever_paired_it() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let (status, pairing) = send(&world, Some(&ana), Method::POST, "/api/browser/pairing", None).await;
    assert_eq!(status, StatusCode::OK, "{pairing}");
    let code = pairing["code"].as_str().unwrap_or_default().to_owned();
    let claim = json!({ "code": code, "deviceId": "chrome-1", "name": "Ana's laptop" });
    let (status, claimed) = send(&world, None, Method::POST, "/api/browser/claim", Some(claim.clone())).await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    let token = claimed["token"].as_str().unwrap_or_default().to_owned();
    let (status, _) = send(&world, None, Method::POST, "/api/browser/claim", Some(claim)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let refused = as_browser(&world, "wrong", Method::GET, "/api/browser/stream?build=x", "").await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let streaming = as_browser(&world, &token, Method::GET, "/api/browser/stream?build=x&platform=mac", "").await;
    assert_eq!(streaming.status(), StatusCode::OK);
    let mut body = streaming.into_body();
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame()).await.expect("a first event");
    let first = first.and_then(Result::ok).and_then(|frame| frame.into_data().ok()).unwrap_or_default();
    assert!(String::from_utf8_lossy(&first).starts_with("data: "));

    let (_, mine) = send(&world, Some(&ana), Method::GET, "/api/browser", None).await;
    assert_eq!(mine["cloud"], true);
    assert_eq!(mine["devices"][0]["device"], "chrome-1");
    assert_eq!(mine["devices"][0]["connected"], true);
    assert_eq!(mine["browsers"].as_array().map(Vec::len), Some(1));
    let (_, theirs) = send(&world, Some(&bia), Method::GET, "/api/browser", None).await;
    assert_eq!(theirs["devices"], json!([]));
    assert_eq!(theirs["browsers"], json!([]));

    let answered = as_browser(&world, &token, Method::POST, "/api/browser/reply", r#"{"type":"pong"}"#).await;
    assert_eq!(answered.status(), StatusCode::NO_CONTENT);
    let (status, _) = send(&world, Some(&bia), Method::DELETE, "/api/browser/devices/chrome-1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&world, Some(&ana), Method::DELETE, "/api/browser/devices/chrome-1", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let gone = as_browser(&world, &token, Method::GET, "/api/browser/stream?build=x", "").await;
    assert_eq!(gone.status(), StatusCode::UNAUTHORIZED);
    drop(body);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_in_person_downloads_the_extension_package() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let request = Request::builder()
        .uri("/api/browser/extension.zip")
        .header("host", "127.0.0.1:7999")
        .header("cookie", ana)
        .body(Body::empty())
        .expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/zip");
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    assert!(bytes.starts_with(b"PK"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ai_sign_in_return_needs_a_session_and_an_open_sign_in() {
    let world = shared_world().await;
    let (status, _) = send(&world, None, Method::GET, "/oauth/loopback/1455/auth/callback?code=x", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let ana = signed(&world, "ana");
    let (status, _) = send(&world, Some(&ana), Method::GET, "/oauth/loopback/1455/auth/callback?code=x", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn paired_chrome(world: &World, cookie: &str, device: &str) -> String {
    let (_, pairing) = send(world, Some(cookie), Method::POST, "/api/browser/pairing", None).await;
    let claim = json!({ "code": pairing["code"], "deviceId": device, "name": device });
    let (_, claimed) = send(world, None, Method::POST, "/api/browser/claim", Some(claim)).await;
    claimed["token"].as_str().expect("token").to_owned()
}

async fn next_event(body: &mut Body) -> Value {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame()).await.expect("an event");
    let data = frame.and_then(Result::ok).and_then(|frame| frame.into_data().ok()).unwrap_or_default();
    let text = String::from_utf8_lossy(&data);
    serde_json::from_str(text.trim().trim_start_matches("data: ")).unwrap_or(Value::Null)
}

async fn relayed(world: &World, token: &str, flow: &str, origin: &str, method: &str, body: &str) -> Value {
    let url = format!("http://localhost:{}/api/token", support::handoff_port());
    let sent = json!({ "flow": flow, "origin": origin, "request": { "method": method, "url": url, "body": body } });
    let answered = as_browser(world, token, Method::POST, "/api/browser/loopback", &sent.to_string()).await;
    assert_eq!(answered.status(), StatusCode::OK);
    let bytes = answered.into_body().collect().await.expect("body").to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_shared_server_the_paired_chrome_opens_the_page_and_relays_what_it_sends_to_the_local_port() {
    let world = shared_world().await;
    let (ana, bia) = (administrator(&world, "ana"), signed(&world, "bia"));
    let start = json!({ "fields": {}, "owner": "org" });
    let (status, _) = send(&world, Some(&ana), Method::POST, "/api/connections/handoff/start", Some(start.clone())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no Chrome is paired yet");
    let token = paired_chrome(&world, &ana, "chrome-ana").await;
    let other = paired_chrome(&world, &bia, "chrome-bia").await;
    let streaming = as_browser(&world, &token, Method::GET, "/api/browser/stream?build=x&platform=mac", "").await;
    let mut events = streaming.into_body();
    let _ = next_event(&mut events).await;
    let (status, started) = send(&world, Some(&ana), Method::POST, "/api/connections/handoff/start", Some(start)).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!((started["opened"].clone(), started["returns"].clone()), (json!(true), json!(false)), "{started}");
    let flow = started["flow"].as_str().expect("flow").to_owned();
    let mut watched = next_event(&mut events).await;
    while watched["type"] == "ping" {
        watched = next_event(&mut events).await;
    }
    assert_eq!((watched["type"].clone(), watched["flow"].clone()), (json!("watch"), json!(flow)), "{watched}");
    assert_eq!((watched["url"].clone(), watched["listen"].clone()), (started["url"].clone(), json!(support::handoff_port())));
    let origin = support::HANDOFF_ORIGIN;
    let stranger = relayed(&world, &token, &flow, "https://evil.test", "GET", "").await;
    assert_eq!(stranger["status"], 403, "{stranger}");
    let theirs = relayed(&world, &other, &flow, origin, "POST", r#"{"token":"stolen"}"#).await;
    assert_eq!(theirs["status"], 403, "{theirs}");
    let status = relayed(&world, &token, &flow, origin, "GET", "").await;
    assert_eq!(status, json!({ "status": 200, "body": { "needsToken": true }, "done": false }));
    let given = relayed(&world, &token, &flow, origin, "POST", r#"{"token":"squ_cloud"}"#).await;
    assert_eq!(given, json!({ "status": 200, "body": "OK", "done": true }));
    let poll = json!({ "flow": flow });
    let (_, done) = send(&world, Some(&ana), Method::POST, "/api/connections/device/poll", Some(poll)).await;
    assert_eq!((done["state"].clone(), done["connection"]["label"].clone()), (json!("done"), json!("handoff:squ_cloud")), "{done}");
    drop(events);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_logic_is_served_to_the_extension_without_a_session() {
    let world = shared_world().await;
    let data = tempfile::tempdir().expect("data");
    server::browser_logic::prepare(data.path());
    let request = Request::builder()
        .uri("/api/browser/logic.js")
        .header("host", "127.0.0.1:7999")
        .header("origin", "chrome-extension://abc")
        .body(Body::empty())
        .expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["content-type"].to_str().unwrap_or_default().starts_with("text/javascript"));
    let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
    let (signature, key) = (header("x-logic-signature"), header("x-logic-key"));
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    assert!(String::from_utf8_lossy(&bytes).contains("globalThis.__logic"));
    assert!(platform::signing::verified(&key, &bytes, &signature), "the served logic is signed");
}
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_kills_an_item_and_killing_an_agent_needs_an_administrator() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(&world, Some(&ana), Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let path = format!("/api/items/{}/kill", item["id"].as_str().expect("id"));
    let (status, _) = send(&world, Some(&bia), Method::POST, &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "someone else's item stays hidden");
    let (_, still) = send(&world, Some(&ana), Method::GET, "/api/items", None).await;
    let open = still.as_array().and_then(|items| items.iter().find(|found| found["id"] == item["id"]).cloned());
    assert!(open.is_some_and(|found| found["doneAt"].is_null()), "{still}");
    let (status, body) = send(&world, Some(&bia), Method::POST, "/api/agents/worker/kill", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "admin_only");
    let (status, _) = send(&world, Some(&ana), Method::POST, &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

fn titles(found: &Value) -> Vec<String> {
    let listed = found.as_array().map(Vec::as_slice).unwrap_or_default();
    listed.iter().filter_map(|entry| entry["item"]["title"].as_str().map(str::to_owned)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_person_sees_only_what_waits_for_them() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    for (cookie, text) in [(&ana, "Corrigir o login"), (&bia, "Trocar o logo")] {
        let made = json!({ "text": text, "issue": null, "model": "auto", "attachments": [] });
        let (status, item) = send(&world, Some(cookie), Method::POST, "/api/items", Some(made)).await;
        assert_eq!(status, StatusCode::OK, "{item}");
    }
    let mut seen = (Vec::new(), Vec::new());
    for _ in 0..400 {
        seen = (
            titles(&send(&world, Some(&ana), Method::GET, "/api/inbox", None).await.1),
            titles(&send(&world, Some(&bia), Method::GET, "/api/inbox", None).await.1),
        );
        if !seen.0.is_empty() && !seen.1.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(seen, (vec!["Corrigir o login".to_owned()], vec!["Trocar o logo".to_owned()]));
    let nope = json!({ "ask": "nope" });
    let (status, _) = send(&world, Some(&bia), Method::POST, "/api/inbox/respond", Some(nope)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
const PARENT: &str = r#"
import { workflow, step } from "sdk";

const spawn = step({
  name: "spawn",
  label: "Filho",
  icon: "sCode",
  async run(ctx) {
    const done = await ctx.child("default", { title: "Filho" });
    return ctx.pass({ done });
  },
});

export default workflow({ name: "parent", steps: [spawn()] });
"#;

fn asking() -> Vec<domain::EngineEvent> {
    let choice = domain::Choice { label: "Sim".into(), description: "segue".into() };
    let question =
        domain::Question { header: "Escopo".into(), text: "Pode?".into(), options: vec![choice], multi: false };
    let ask =
        domain::AgentAsk { id: domain::AskId("ask-ana".into()), kind: domain::AskKind::Questions(vec![question]) };
    vec![domain::EngineEvent::SessionStarted(domain::SessionId("s-ana".into())), domain::EngineEvent::Asked(ask)]
}

async fn inbox_of(world: &World, cookie: &str) -> Vec<Value> {
    send(world, Some(cookie), Method::GET, "/api/inbox", None).await.1.as_array().cloned().unwrap_or_default()
}

async fn asked_of(world: &World, cookie: &str, kind: &str) -> Value {
    for _ in 0..400 {
        if let Some(found) = inbox_of(world, cookie).await.into_iter().find(|entry| entry["kind"] == kind) {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("no {kind} for ana: {:?}", inbox_of(world, cookie).await)
}

async fn created_by(world: &World, cookie: &str, body: Value) -> String {
    let (status, item) = send(world, Some(cookie), Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    item["id"].as_str().expect("id").to_owned()
}

async fn refused_to_bia(world: &World, ana: &str, bia: &str, entry: &Value, response: Value) {
    let body = json!({ "ask": entry["id"], "response": response });
    let (status, _) = send(world, Some(bia), Method::POST, "/api/inbox/respond", Some(body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "someone else's ask stays hidden");
    assert!(inbox_of(world, bia).await.is_empty());
    let still = inbox_of(world, ana).await;
    assert!(still.iter().any(|kept| kept["id"] == entry["id"]), "the ask stays open: {still:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_else_cannot_answer_an_agent_question_from_the_inbox() {
    let world = shared_world_with(&[], asking()).await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    created_by(&world, &ana, made).await;
    let entry = asked_of(&world, &ana, "question").await;
    assert_eq!(entry["session"], "s-ana");
    refused_to_bia(&world, &ana, &bia, &entry, json!({ "kind": "ask", "answers": ["Sim"] })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_else_cannot_answer_a_call_permission_from_the_inbox() {
    let tool = domain::mcp::served_name(
        &domain::mcp::connectors_server(),
        &domain::mcp::connector_tool("Fake", "desk.issue"),
    );
    let rule = domain::permission::Rule::new(domain::permission::Grant::Tool(tool), domain::permission::Behavior::Ask);
    let list = domain::permission::Allowed::of([rule]);
    domain::permission::allowed::install(list, std::sync::Arc::new(|_: &domain::permission::Allowed| {}), std::sync::Arc::new(domain::permission::Manual::at(1)));
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    world.store.set_owner(store::ownership::CONNECTION, "c1", "ana").expect("owner");
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    let id = created_by(&world, &ana, made).await;
    asked_of(&world, &ana, "notice").await;
    let path = format!("/api/items/{id}/steps/approve/input");
    let approve = json!({ "action": "approve", "payload": null });
    let (status, body) = send(&world, Some(&ana), Method::POST, &path, Some(approve)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let entry = asked_of(&world, &ana, "permission").await;
    assert!(entry["session"].is_null(), "{entry}");
    refused_to_bia(&world, &ana, &bia, &entry, json!({ "kind": "permission", "decision": "allowed" })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_else_cannot_answer_an_ask_in_a_child_item_from_the_inbox() {
    let world = shared_world_with(&[("workflows/parent.ts", PARENT)], asking()).await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let made = json!({ "text": "Pai", "workflow": "parent", "issue": null, "model": "auto", "attachments": [] });
    let parent = created_by(&world, &ana, made).await;
    let entry = asked_of(&world, &ana, "question").await;
    assert_ne!(entry["item"]["id"], parent.as_str(), "the ask is in the child");
    assert_eq!(entry["item"]["open"], parent.as_str());
    refused_to_bia(&world, &ana, &bia, &entry, json!({ "kind": "ask", "answers": ["Sim"] })).await;
}

async fn by_token(world: &World, token: &str, method: Method, path: &str) -> StatusCode {
    let request = Request::builder().method(method).uri(path).header("host", "127.0.0.1:7999");
    let request = request.header("authorization", format!("Bearer {token}")).body(Body::empty()).expect("request");
    world.router.clone().oneshot(request).await.expect("response").status()
}

async fn asked_by_a_terminal(world: &World) -> (Value, String) {
    let (status, asked) =
        send(world, None, Method::POST, "/api/auth/device/request", Some(json!({ "name": "mac da ana" }))).await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    let code = asked["code"].as_str().expect("code").to_owned();
    (json!({ "code": asked["device"] }), code)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_signs_in_once_the_person_approves_it_and_out_when_they_revoke_it() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let (secret, code) = asked_by_a_terminal(&world).await;
    let exchanged = || send(&world, None, Method::POST, "/api/auth/device", Some(secret.clone()));
    let (status, waiting) = exchanged().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{waiting}");
    let page = format!("/api/account/device-requests/{code}");
    let (status, _) = send(&world, None, Method::GET, &page, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, seen) = send(&world, Some(&ana), Method::GET, &page, None).await;
    assert_eq!((status, seen["name"].as_str()), (StatusCode::OK, Some("mac da ana")), "{seen}");
    let (status, _) = send(&world, Some(&ana), Method::POST, &page, Some(json!({ "approve": true }))).await;
    assert!(status.is_success(), "{status}");
    let (status, opened) = exchanged().await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let token = opened["token"].as_str().expect("token").to_owned();
    let (status, _) = exchanged().await;
    assert_eq!(status, StatusCode::GONE, "a request opens one device");
    assert_eq!(by_token(&world, &token, Method::GET, "/api/items").await, StatusCode::OK);
    assert_eq!(by_token(&world, &token, Method::GET, "/api/account/devices").await, StatusCode::FORBIDDEN);
    assert_eq!(by_token(&world, "other", Method::GET, "/api/items").await, StatusCode::UNAUTHORIZED);
    let (_, listed) = send(&world, Some(&ana), Method::GET, "/api/account/devices", None).await;
    assert_eq!(listed[0]["name"], "mac da ana", "{listed}");
    assert!(listed[0].get("token").is_none(), "{listed}");
    let path = format!("/api/account/devices/{}", listed[0]["id"].as_str().expect("id"));
    let bia = signed(&world, "bia");
    send(&world, Some(&bia), Method::DELETE, &path, None).await;
    assert_eq!(by_token(&world, &token, Method::GET, "/api/items").await, StatusCode::OK);
    send(&world, Some(&ana), Method::DELETE, &path, None).await;
    assert_eq!(by_token(&world, &token, Method::GET, "/api/items").await, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_terminal_gets_no_token_and_a_decision_is_taken_once() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let (secret, code) = asked_by_a_terminal(&world).await;
    let page = format!("/api/account/device-requests/{code}");
    let (status, _) = send(&world, Some(&ana), Method::POST, &page, Some(json!({ "approve": false }))).await;
    assert!(status.is_success(), "{status}");
    let (status, _) = send(&world, Some(&ana), Method::POST, &page, Some(json!({ "approve": true }))).await;
    assert_eq!(status, StatusCode::GONE);
    let (status, _) = send(&world, None, Method::POST, "/api/auth/device", Some(secret)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_with_a_token_ends_only_that_device() {
    let world = shared_world().await;
    let ana = signed(&world, "ana");
    let mut tokens = Vec::new();
    for _ in 0..2 {
        let (secret, code) = asked_by_a_terminal(&world).await;
        let page = format!("/api/account/device-requests/{code}");
        send(&world, Some(&ana), Method::POST, &page, Some(json!({ "approve": true }))).await;
        let (_, opened) = send(&world, None, Method::POST, "/api/auth/device", Some(secret)).await;
        tokens.push(opened["token"].as_str().expect("token").to_owned());
    }
    by_token(&world, &tokens[0], Method::POST, "/api/auth/logout").await;
    assert_eq!(by_token(&world, &tokens[0], Method::GET, "/api/items").await, StatusCode::UNAUTHORIZED);
    assert_eq!(by_token(&world, &tokens[1], Method::GET, "/api/items").await, StatusCode::OK);
    world.store.close_sessions_of(&UserId("ana".into())).expect("closed");
    assert_eq!(by_token(&world, &tokens[1], Method::GET, "/api/items").await, StatusCode::UNAUTHORIZED);
}

async fn phone_code(world: &World, cookie: &str) -> String {
    let (status, issued) = send(world, Some(cookie), Method::POST, "/api/account/device-code", None).await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    assert!(issued["expiresIn"].as_i64().is_some_and(|lasts| (1..=120).contains(&lasts)), "{issued}");
    let (page, code) = issued["url"].as_str().and_then(|url| url.split_once('#')).expect("url");
    assert!(page.ends_with("/connect"), "{issued}");
    code.to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_signs_in_with_the_code_the_page_shows_and_only_once() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let (status, _) = send(&world, None, Method::POST, "/api/account/device-code", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let code = phone_code(&world, &ana).await;
    let sent = json!({ "code": code, "device": "Celular da Ana" });
    let scanned = || send(&world, None, Method::POST, "/api/auth/device", Some(sent.clone()));
    let (status, opened) = scanned().await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let token = opened["token"].as_str().expect("token").to_owned();
    assert_eq!(scanned().await.0, StatusCode::GONE, "a code opens one device");
    assert_eq!(by_token(&world, &token, Method::GET, "/api/items").await, StatusCode::OK);
    let issue = by_token(&world, &token, Method::POST, "/api/account/device-code").await;
    assert_eq!(issue, StatusCode::FORBIDDEN, "a device does not let another in");
    let (_, listed) = send(&world, Some(&ana), Method::GET, "/api/account/devices", None).await;
    assert_eq!((listed[0]["kind"].as_str(), listed[0]["name"].as_str()), (Some("mobile"), Some("Celular da Ana")));
    let (_, others) = send(&world, Some(&bia), Method::GET, "/api/account/devices", None).await;
    assert_eq!(others, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_code_or_closing_the_page_ends_the_one_before_and_nobody_else_s() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let exchange = async |code: &str| send(&world, None, Method::POST, "/api/auth/device", Some(json!({ "code": code }))).await.0;
    let (first, hers) = (phone_code(&world, &ana).await, phone_code(&world, &bia).await);
    let second = phone_code(&world, &ana).await;
    assert_eq!(exchange(&first).await, StatusCode::GONE);
    let (status, _) = send(&world, Some(&ana), Method::DELETE, "/api/account/device-code", None).await;
    assert!(status.is_success(), "{status}");
    assert_eq!(exchange(&second).await, StatusCode::GONE);
    assert_eq!(exchange(&hers).await, StatusCode::OK);
}

fn artifact(world: &World, id: &str, session: &str) {
    let meta = json!({
        "id": id, "title": "Vendas", "name": "a.csv", "kind": "text", "session": session, "source": "/w/a.csv",
        "publishedAt": 1, "size": 3, "revision": "r1", "owner": "ana",
    });
    let objects = objects::Objects::folder(world.dir.path().join("data"));
    for (name, bytes) in [("meta.json", meta.to_string()), ("r1/a.csv", "a,b".to_owned())] {
        let key = objects::Key::new(format!("artifacts/{id}/{name}")).expect("key");
        objects.now().put(&key, bytes.into_bytes(), objects::Put::of("text/csv")).expect("put");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_sees_the_session_opens_what_it_published() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    world.store.set_owner(store::ownership::SESSION, "s-bia", "bia").expect("owner");
    artifact(&world, "ab12", "s-unknown");
    artifact(&world, "cd34", "s-bia");
    for (id, owner, other) in [("ab12", &ana, &bia), ("cd34", &bia, &ana)] {
        for path in [format!("/api/artifacts/{id}"), format!("/api/artifacts/{id}/content")] {
            let (status, _) = send(&world, Some(other), Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            let (status, body) = send(&world, Some(owner), Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            assert!(body["owner"].is_null() && body["revision"].is_null(), "kept inside: {body}");
        }
    }
    let (status, _) = send(&world, None, Method::GET, "/api/artifacts/ab12/content", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_else_s_attachment_does_not_go_into_an_item() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let objects = objects::Objects::folder(world.dir.path().join("data"));
    let key = objects::Key::new("attachments/ab12/nota.txt").expect("key");
    objects.now().put(&key, b"oi".to_vec(), objects::Put::of("text/plain")).expect("put");
    world.store.attachment_uploaded("ab12", "ana").expect("uploaded");
    for (cookie, carried) in [(&bia, json!([])), (&ana, json!(["object://attachments/ab12/nota.txt"]))] {
        let made = json!({ "text": "Corrigir", "issue": null, "model": "auto", "attachments": ["ab12"] });
        let (status, item) = send(&world, Some(cookie), Method::POST, "/api/items", Some(made)).await;
        assert_eq!(status, StatusCode::OK, "{item}");
        let id = domain::workflow::ItemId::from(item["id"].as_str().expect("id"));
        let kept = world.handle.item(&id).expect("item").expect("kept");
        assert_eq!(kept.input["attachments"], carried);
    }
    assert!(world.store.unused_attachments().expect("unused").is_empty());
    let page = "/api/attachments/ab12";
    assert_eq!(send(&world, Some(&ana), Method::GET, page, None).await.0, StatusCode::OK);
    assert_eq!(send(&world, Some(&bia), Method::GET, page, None).await.0, StatusCode::NOT_FOUND);
    world.store.share_attachment("ab12", "bia").expect("shared");
    assert_eq!(send(&world, Some(&bia), Method::GET, page, None).await.0, StatusCode::OK);
}

async fn device_of(world: &World, person: &str) -> String {
    let cookie = signed(world, person);
    let (secret, code) = asked_by_a_terminal(world).await;
    let page = format!("/api/account/device-requests/{code}");
    send(world, Some(&cookie), Method::POST, &page, Some(json!({ "approve": true }))).await;
    let (_, opened) = send(world, None, Method::POST, "/api/auth/device", Some(secret)).await;
    opened["token"].as_str().expect("token").to_owned()
}

async fn sent_by(world: &World, token: &str, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(path).header("host", "127.0.0.1:7999");
    let request = request.header("authorization", format!("Bearer {token}")).header("content-type", "application/json");
    let request = request.body(Body::from(body.to_string())).expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_in_the_cloud_works_in_a_folder_of_the_server_and_belongs_to_one_person() {
    let world = shared_world().await;
    let (ana, bia) = (device_of(&world, "ana").await, device_of(&world, "bia").await);
    let wanted = json!({ "folder": "/etc" });
    let (status, opened) = sent_by(&world, &ana, Method::POST, "/api/terminal", wanted).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let folder = opened["folder"].as_str().expect("folder");
    assert!(folder.contains("worktrees"), "the folder the terminal asks for is not used: {folder}");
    let path = format!("/api/terminal/{}/commands", opened["id"].as_str().expect("id"));
    let command = json!({ "id": 1, "payload": { "type": "background_jobs" } });
    let (status, _) = sent_by(&world, &bia, Method::POST, &path, command.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = sent_by(&world, &ana, Method::POST, &path, command).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let wanted = json!({ "application": "missing" });
    let (status, _) = sent_by(&world, &ana, Method::POST, "/api/terminal", wanted).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_never_continues_the_conversation_of_someone_else() {
    let world = shared_world().await;
    let ana = device_of(&world, "ana").await;
    let bia = device_of(&world, "bia").await;
    let (_, opened) = sent_by(&world, &bia, Method::POST, "/api/terminal", json!({})).await;
    let hers = format!("/api/terminal/{}/commands", opened["id"].as_str().expect("id"));
    let request = domain::PromptRequest::plain("/x".into(), "oi", app::Model::new("m1", "Modelo Um"));
    let command = app::ClientCommand::SubmitPrompt { run: domain::RunId::new(), request };
    let body = serde_json::to_value(app::Envelope { id: app::RequestId(1), payload: command }).expect("json");
    sent_by(&world, &bia, Method::POST, &hers, body).await;
    let kept = || world.store.recorded_owner(store::ownership::SESSION, support::SESSION).expect("read");
    for _ in 0..200 {
        if kept().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(kept().as_deref(), Some("bia"), "the conversation belongs to whoever started it");
    let (_, opened) = sent_by(&world, &ana, Method::POST, "/api/terminal", json!({})).await;
    let path = format!("/api/terminal/{}/commands", opened["id"].as_str().expect("id"));
    let mut request = domain::PromptRequest::plain("/x".into(), "oi", app::Model::new("m1", "Modelo Um"));
    request.session.resume = Some(app::SessionId(support::SESSION.into()));
    let command = app::ClientCommand::SubmitPrompt { run: domain::RunId::new(), request };
    let body = serde_json::to_value(app::Envelope { id: app::RequestId(1), payload: command }).expect("json");
    let (status, answer) = sent_by(&world, &ana, Method::POST, &path, body).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(world.engine.requests().len(), 1);
}

const HELLO: &str = "import { workflow, step } from \"sdk\";\nconst only = step({ name: \"only\", async run(ctx) { const r = await ctx.exec(\"printf oi\"); return ctx.pass({ said: r.stdout }); } });\nexport default workflow({ name: \"hello\", steps: [only()] });\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_runs_a_workflow_in_the_cloud_and_nobody_else_follows_or_cancels_it() {
    let world = shared_world_with(&[("workflows/hello.ts", HELLO)], Vec::new()).await;
    let (ana, bia) = (device_of(&world, "ana").await, device_of(&world, "bia").await);
    let wanted = json!({ "workflow": "hello", "item": { "title": "pela nuvem" }, "model": "Modelo Um" });
    let cookie = signed(&world, "caio");
    let (status, _) = send(&world, Some(&cookie), Method::POST, "/api/cli/runs", Some(wanted.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a page cannot ask for it");
    let (status, started) = sent_by(&world, &ana, Method::POST, "/api/cli/runs", wanted).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let id = started["item"].as_str().expect("item").to_owned();
    let (events, cancel) = (format!("/api/cli/runs/{id}/events"), format!("/api/cli/runs/{id}/cancel"));
    assert_eq!(by_token(&world, &bia, Method::GET, &events).await, StatusCode::NOT_FOUND);
    let (status, _) = sent_by(&world, &bia, Method::POST, &cancel, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let request = Request::builder().uri(&events).header("host", "127.0.0.1:7999");
    let request = request.header("authorization", format!("Bearer {ana}")).body(Body::empty()).expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let told = tokio::time::timeout(std::time::Duration::from_secs(60), response.into_body().collect()).await;
    let told = told.expect("it ends").expect("body").to_bytes();
    let told = String::from_utf8_lossy(&told);
    assert!(told.contains("item_ended") && told.contains("pela nuvem"), "{told}");
    let item = world.handle.item(&domain::workflow::ItemId::from(id.as_str())).expect("read").expect("item");
    assert_eq!((item.input["creator"].as_str(), item.input["model"].as_str()), (Some("ana"), Some("m1")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_teammate_s_process_uses_the_same_storage_under_the_same_rule() {
    let world = shared_world().await;
    let data = world.dir.path().join("data");
    let key = objects::Key::new("attachments/ab12/nota.txt").expect("key");
    let lead = server::storage::guarded(objects::Objects::folder(&data), &world.store);
    lead.put(&key, b"oi".to_vec(), objects::Put::of("text/plain")).await.expect("put");
    world.store.attachment_uploaded("ab12", "ana").expect("uploaded");
    let mine = tokio::task::spawn_blocking(move || {
        let mine = server::storage::for_process(&data).expect("storage");
        let seen = |owner| mine.allows(&key, owner);
        assert!(seen(Some("ana")) && !seen(Some("bia")) && !seen(None));
        mine.now().read(&key, 10).expect("read")
    });
    assert_eq!(mine.await.expect("process").as_deref(), Some(b"oi".as_slice()));
    assert!(objects::installed().is_some(), "what the engine of that process uses");
}

fn lent() -> Value {
    json!({ "computer": {
        "name": "mac da ana", "folder": "/Users/ana/loja", "os": "macos", "shell": "zsh",
        "repository": true, "instructions": "Use tabs.",
    } })
}

async fn heard(world: &World, token: &str, id: &str, done: impl Fn(&app::ServerEvent) -> bool) -> Vec<app::ServerEvent> {
    use futures_util::StreamExt;
    let request = Request::builder().uri(format!("/api/terminal/{id}/events")).header("host", "127.0.0.1:7999");
    let request = request.header("authorization", format!("Bearer {token}")).body(Body::empty()).expect("request");
    let response = world.router.clone().oneshot(request).await.expect("response");
    let mut body = response.into_body().into_data_stream();
    let mut found: Vec<app::ServerEvent> = Vec::new();
    while !found.iter().any(&done) {
        let soon = std::time::Duration::from_secs(30);
        let chunk = tokio::time::timeout(soon, body.next()).await.expect("in time").expect("a chunk").expect("bytes");
        let text = String::from_utf8_lossy(&chunk).into_owned();
        let data = text.lines().filter_map(|line| line.strip_prefix("data:"));
        found.extend(data.filter_map(|data| serde_json::from_str(data.trim()).ok()));
    }
    found
}

async fn submitted(world: &World, token: &str, id: &str, resume: Option<&str>) -> StatusCode {
    let mut request = domain::PromptRequest::plain("/x".into(), "arrume a loja", app::Model::new("m1", "Modelo Um"));
    request.session.resume = resume.map(|session| app::SessionId(session.into()));
    let command = app::ClientCommand::SubmitPrompt { run: domain::RunId::new(), request };
    let body = serde_json::to_value(app::Envelope { id: app::RequestId(1), payload: command }).expect("json");
    sent_by(world, token, Method::POST, &format!("/api/terminal/{id}/commands"), body).await.0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lent_folder_is_worked_on_through_the_terminal_that_lent_it() {
    let world = shared_world().await;
    let (ana, bia) = (device_of(&world, "ana").await, device_of(&world, "bia").await);
    let (status, opened) = sent_by(&world, &ana, Method::POST, "/api/terminal", lent()).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let id = opened["id"].as_str().expect("id").to_owned();
    assert_eq!(submitted(&world, &ana, &id, None).await, StatusCode::ACCEPTED);
    heard(&world, &ana, &id, |event| matches!(event, app::ServerEvent::Run { event, .. } if event.is_terminal())).await;
    let request = world.engine.requests().pop().expect("a request");
    let told = request.session.append_system.clone().unwrap_or_default();
    assert!(told.contains("/Users/ana/loja") && told.contains("Use tabs."), "{told}");
    let computer = request.host.credentials.computer.clone().expect("the computer");
    let asked = std::thread::spawn(move || {
        let stop = std::sync::atomic::AtomicBool::new(false);
        computer.0.run("Read", &json!({ "file_path": "a.txt" }), &stop)
    });
    let called = heard(&world, &ana, &id, |event| matches!(event, app::ServerEvent::Call { .. })).await;
    let call = called.iter().find_map(|event| match event {
        app::ServerEvent::Call { call, tool, input } => Some((*call, tool.clone(), input.clone())),
        _ => None,
    });
    let (call, tool, input) = call.expect("a call");
    assert_eq!((tool.as_str(), input["file_path"].as_str()), ("Read", Some("a.txt")));
    let path = format!("/api/terminal/{id}/calls/{call}");
    let answer = json!({ "content": "um", "is_error": false, "images": [] });
    let (status, _) = sent_by(&world, &bia, Method::POST, &path, answer.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nobody else answers for this computer");
    sent_by(&world, &ana, Method::POST, &path, answer).await;
    let answered = tokio::task::spawn_blocking(move || asked.join().expect("answered")).await.expect("joined");
    assert_eq!(answered["content"], "um");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_of_a_lent_folder_goes_on_only_where_that_folder_is() {
    let world = shared_world().await;
    let ana = device_of(&world, "ana").await;
    let (_, opened) = sent_by(&world, &ana, Method::POST, "/api/terminal", lent()).await;
    let id = opened["id"].as_str().expect("id").to_owned();
    submitted(&world, &ana, &id, None).await;
    let kept = || world.store.recorded_owner(store::ownership::COMPUTER, support::SESSION).expect("read");
    for _ in 0..200 {
        if kept().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(kept().as_deref(), Some("mac da ana: /Users/ana/loja"));
    let message = json!({ "text": "e agora?" });
    let path = format!("/api/sessions/{}/messages", support::SESSION);
    let (status, refused) = sent_by(&world, &ana, Method::POST, &path, message).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.to_string().contains("/Users/ana/loja"), "{refused}");
    let (_, elsewhere) = sent_by(&world, &ana, Method::POST, "/api/terminal", json!({})).await;
    let elsewhere = elsewhere["id"].as_str().expect("id").to_owned();
    assert_eq!(submitted(&world, &ana, &elsewhere, Some(support::SESSION)).await, StatusCode::CONFLICT);
    let (_, again) = sent_by(&world, &ana, Method::POST, "/api/terminal", lent()).await;
    let again = again["id"].as_str().expect("id").to_owned();
    assert_eq!(submitted(&world, &ana, &again, Some(support::SESSION)).await, StatusCode::ACCEPTED);
    let mut root = lent();
    root["computer"]["folder"] = json!("/");
    let (status, _) = sent_by(&world, &ana, Method::POST, "/api/terminal", root).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

async fn conversations(world: &World, cookie: &str) -> Value {
    let (status, inbox) = send(world, Some(cookie), Method::GET, "/api/conversations", None).await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    inbox
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_is_a_conversation_only_for_who_asked_and_each_keeps_their_own_marks() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let made = json!({ "text": "Corrigir", "issue": null, "model": "auto", "attachments": [] });
    let item = created_by(&world, &ana, made).await;
    let id = format!("t-{item}");
    let inbox = conversations(&world, &ana).await;
    assert_eq!((&inbox["conversations"][0]["id"], &inbox["conversations"][0]["task"]), (&json!(id), &json!(item)));
    let sections = inbox["sections"].as_array().expect("sections");
    let placed = sections.iter().filter(|section| section["conversations"] == json!([id])).count();
    assert_eq!(placed, 1, "{inbox}");
    assert_eq!(conversations(&world, &bia).await["conversations"], json!([]));
    let path = format!("/api/conversations/{id}");
    for (method, body) in [(Method::GET, None), (Method::PATCH, Some(json!({ "pinned": true })))] {
        assert_eq!(send(&world, Some(&bia), method, &path, body).await.0, StatusCode::NOT_FOUND);
    }
    let pin = json!({ "pinned": true, "muted": true });
    let (status, changed) = send(&world, Some(&ana), Method::PATCH, &path, Some(pin)).await;
    assert_eq!((status, &changed["pinned"], &changed["muted"]), (StatusCode::OK, &json!(true), &json!(true)));
    let (status, _) = send(&world, Some(&ana), Method::POST, &format!("{path}/read"), None).await;
    assert!(status.is_success(), "{status}");
    let (_, thread) = send(&world, Some(&ana), Method::GET, &path, None).await;
    assert_eq!(thread["conversation"]["unread"], json!(0), "{thread}");
    assert_eq!(thread["messages"][0]["blocks"][0]["item"], json!(item), "{thread}");
    let (status, refused) = send(&world, Some(&ana), Method::PATCH, &path, Some(json!({ "archived": true }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(send(&world, None, Method::GET, "/api/conversations", None).await.0, StatusCode::UNAUTHORIZED);
}

const TALKER: &str = "---\nname: lume\nlabel: Lume\ndescription: Pesquisa\ntalks: true\npermissionMode: auto\nmodel: auto\n---\nVocê pesquisa.";

const TALK: &str = r#"
import { workflow, step, chat } from "sdk";
const talk = step({
  name: "talk",
  async run(ctx) {
    const done = await ctx.agent(ctx.item.agent || "worker", { prompt: ctx.item.description }, { inPlace: true });
    await ctx.waitHuman([chat(done.session, { composer: true })]);
    return ctx.pass({ session: done.session });
  },
});
export default workflow({ name: "talk", aside: true, accepts: [], steps: [talk()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_person_talks_to_an_agent_that_talks_and_to_no_other() {
    let world = shared_world_with(&[("agents/lume.md", TALKER), ("workflows/talk.ts", TALK)], Vec::new()).await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let (_, contacts) = send(&world, Some(&ana), Method::GET, "/api/contacts", None).await;
    let names: Vec<&str> =
        contacts[0]["contacts"].as_array().expect("agents").iter().filter_map(|one| one["id"].as_str()).collect();
    assert!(names.contains(&"lume") && !names.contains(&"worker"), "{contacts}");
    let first = json!({ "text": "Compara os preços", "model": "auto", "effort": "medium", "attachments": [] });
    let start = |members: Value| json!({ "members": members, "title": null, "first": first.clone() });
    for members in [json!(["worker"]), json!(["lume", "aside"])] {
        let (status, body) = send(&world, Some(&ana), Method::POST, "/api/conversations", Some(start(members))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let (status, made) =
        send(&world, Some(&ana), Method::POST, "/api/conversations", Some(start(json!(["lume"])))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!((&made["task"], &made["items"], &made["title"]), (&Value::Null, &json!([]), &json!("Compara os preços")));
    let members = made["members"].as_array().expect("members");
    assert!(members.iter().any(|one| one["contact"]["name"] == "Lume"), "{made}");
    let path = format!("/api/conversations/{}", made["id"].as_str().expect("id"));
    assert_eq!(send(&world, Some(&bia), Method::GET, &path, None).await.0, StatusCode::NOT_FOUND);
    let (status, archived) = send(&world, Some(&ana), Method::PATCH, &path, Some(json!({ "archived": true }))).await;
    assert_eq!((status, &archived["archived"]), (StatusCode::OK, &json!(true)), "{archived}");
}

async fn begun(world: &World, cookie: &str, path: &str) -> Value {
    for _ in 0..200 {
        let (_, thread) = send(world, Some(cookie), Method::GET, path, None).await;
        if thread["conversation"]["session"].is_string() {
            return thread["conversation"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Value::Null
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_opens_a_task_inside_its_conversation_and_only_for_its_person() {
    use domain::workflow::desk::{Desk, Opening};
    let world = shared_world_with(&[("agents/lume.md", TALKER), ("workflows/talk.ts", TALK)], support::script()).await;
    let ana = signed(&world, "ana");
    let first = json!({ "text": "Oi", "model": "auto", "effort": "medium", "attachments": [], "conversation": "t-x" });
    let wanted = json!({ "members": ["lume"], "title": null, "first": first });
    let (_, made) = send(&world, Some(&ana), Method::POST, "/api/conversations", Some(wanted)).await;
    let id = made["id"].as_str().expect("id").to_owned();
    let path = format!("/api/conversations/{id}");
    let talk = begun(&world, &ana, &path).await;
    let session = talk["session"].as_str().expect("a session").to_owned();
    let open = |asker: &'static str, session: String| {
        tokio::task::spawn_blocking(move || {
            let opening = Opening { title: "Corrigir o botão".into(), description: "Some".into(), application: None };
            server::ConversationDesk.open(asker, &session, &opening)
        })
    };
    assert!(open("bia", session.clone()).await.expect("ran").is_err(), "someone else's conversation");
    assert!(open("ana", "s-other".into()).await.expect("ran").is_err(), "not a conversation");
    let opened = open("ana", session).await.expect("ran").expect("opened");
    let (_, thread) = send(&world, Some(&ana), Method::GET, &path, None).await;
    assert_eq!(thread["conversation"]["items"], json!([opened.id]), "{thread}");
    let inbox = conversations(&world, &ana).await;
    let listed: Vec<&str> =
        inbox["conversations"].as_array().expect("listed").iter().filter_map(|one| one["id"].as_str()).collect();
    assert_eq!(listed, [id.as_str()], "the task lives in its conversation: {inbox}");
}

const GATHERS: &str = r#"
import { workflow, step } from "sdk";
const look = step({ name: "look", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({}); } });
export default workflow({ name: "secretly", groups: { link: "join" }, accepts: ["text"], steps: [look()] });
"#;

fn written(folder: &str, file: &str, text: &str) {
    let file = std::path::Path::new(folder).join(brand::DIR).join(file);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("file");
}

fn application_of(world: &World, owner: &str, name: &str, folders: &[&str]) -> String {
    let repository = |(at, folder): (usize, &&str)| store::Repository {
        id: format!("{name}-{at}"),
        directory: (*folder).to_owned(),
        ..store::Repository::default()
    };
    let repositories = folders.iter().enumerate().map(repository).collect();
    let made = store::Application { id: name.into(), name: name.into(), repositories, ..store::Application::default() };
    world.store.save_application(&made).expect("application");
    world.store.set_owner(store::ownership::APPLICATION, name, owner).expect("owner");
    name.to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_memories_of_an_application_are_seen_and_changed_only_by_who_sees_it() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), administrator(&world, "bia"));
    let own = own_folder(&world, "ana", "loja");
    written(&own, "memory/own.md", "kept in the store of ana");
    let outside = world.dir.path().join("outside").to_string_lossy().into_owned();
    written(&outside, "memory/secret.md", "outside of every area");
    let of_bia = own_folder(&world, "bia", "segredo");
    written(&of_bia, "memory/secret.md", "in the area of another person");
    application_of(&world, "ana", "loja", &[&own, &outside, &of_bia, "/srv/two/workspaces/ana/loja-3"]);

    let (status, listed) = send(&world, Some(&ana), Method::GET, "/api/memories", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let shown = &listed["applications"][0]["repositories"];
    assert_eq!(shown.as_array().map(Vec::len), Some(2), "{shown}");
    assert_eq!(shown[0]["team"][0]["text"], "kept in the store of ana");
    assert_eq!(shown[1]["directory"], "/srv/two/workspaces/ana/loja-3", "one that only another server has");
    assert!(!listed.to_string().contains("outside of") && !listed.to_string().contains("another person"), "{listed}");

    let (_, theirs) = send(&world, Some(&bia), Method::GET, "/api/memories", None).await;
    assert_eq!(theirs["applications"], json!([]), "{theirs}");
    let remember = json!({ "op": "remember", "kind": "semantic", "text": "x", "tags": [], "touches": [] });
    for shelf in [json!({ "scope": "application", "id": "loja" }), json!({ "scope": "repository", "directory": own })] {
        let body = json!({ "shelf": shelf, "edit": remember });
        let (status, told) = send(&world, Some(&bia), Method::POST, "/api/memories", Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{told}");
        let body = json!({ "from": { "scope": "global" }, "id": 1, "to": shelf });
        let (status, told) = send(&world, Some(&bia), Method::POST, "/api/memories/move", Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{told}");
    }
    let (status, _) = send(&world, Some(&ana), Method::POST, "/api/memories", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let caio = administrator(&world, "caio");
    let mine = own_folder(&world, "caio", "mesa");
    application_of(&world, "caio", "mesa", &[&mine, &outside]);
    for (folder, expected) in [(&mine, StatusCode::OK), (&outside, StatusCode::NOT_FOUND)] {
        let body = json!({ "shelf": { "scope": "repository", "directory": folder }, "edit": remember });
        let (status, told) = send(&world, Some(&caio), Method::POST, "/api/memories", Some(body)).await;
        assert_eq!(status, expected, "{folder}: {told}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_groups_items_and_what_is_asked_aside_look_only_at_applications_the_person_sees() {
    let world = shared_world().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    let own = own_folder(&world, "ana", "loja");
    written(&own, "workflows/secretly.ts", GATHERS);
    application_of(&world, "ana", "loja", &[&own]);
    let path = "/api/workflows/grouping?application=loja";
    let (_, mine) = send(&world, Some(&ana), Method::GET, path, None).await;
    assert_eq!(mine["workflow"], "secretly", "{mine}");
    let (_, theirs) = send(&world, Some(&bia), Method::GET, path, None).await;
    assert_ne!(theirs["workflow"], "secretly", "{theirs}");
    let ask = |id: &str| json!({ "text": "oi?", "application": id });
    let (_, there) = send(&world, Some(&bia), Method::POST, "/api/btw", Some(ask("loja"))).await;
    let (_, nowhere) = send(&world, Some(&bia), Method::POST, "/api/btw", Some(ask("nope"))).await;
    assert_eq!(there, nowhere, "whether it exists is not told");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_reads_where_it_starts_from_only_with_a_connection_of_its_person() {
    let world = shared_world().await;
    let bia = signed(&world, "bia");
    let kept = world.store.connection("c1").expect("read").expect("c1");
    let of_ana = store::ConnectionRecord { id: "c-ana".into(), ..kept };
    world.store.save_connection(&of_ana).expect("connection");
    world.store.set_owner(store::ownership::CONNECTION, "c-ana", "ana").expect("owner");
    for connection in [json!("c-ana"), json!("c1"), Value::Null] {
        let source = json!({ "kind": "issue", "subject": "BIG-1", "connection": connection });
        let body = json!({ "text": "x", "sources": [source], "attachments": [] });
        let (status, told) = send(&world, Some(&bia), Method::POST, "/api/items", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{connection}: {told}");
    }
    assert!(world.provider.calls.lock().expect("calls").is_empty(), "the account of another person was used");
}
