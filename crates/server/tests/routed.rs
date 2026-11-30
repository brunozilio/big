#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use domain::principal::{Principal, UserId};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use support::World;
use tower::ServiceExt;

const PURCHASE: &str = r#"
import { workflow, role, admins } from "sdk";
import { approve, handoff } from "workflows/steps";

export default workflow({
  name: "compra",
  steps: [
    approve({ text: (item) => `Aprovar ${item.title}`, assignTo: role("controller") }),
    handoff({ text: "Liberar o pagamento", assignTo: admins() }),
  ],
});
"#;

fn signed(world: &World, user: &str) -> String {
    let person = Principal { user: UserId(user.into()), email: format!("{user}@example.com"), name: user.into() };
    world.store.ensure_user(&person, 0).expect("user");
    let token = format!("token-{user}");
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

async fn inbox(world: &World, cookie: &str) -> Vec<Value> {
    send(world, cookie, Method::GET, "/api/inbox", None).await.1.as_array().cloned().unwrap_or_default()
}

async fn inbox_until(world: &World, cookie: &str, wanted: usize, step: &str) -> Vec<Value> {
    for _ in 0..400 {
        let found: Vec<Value> =
            inbox(world, cookie).await.into_iter().filter(|entry| entry["item"]["step"] == step).collect();
        if found.len() == wanted {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("never {wanted} at {step}: {:?}", inbox(world, cookie).await)
}

async fn bought(world: &World, cookie: &str, title: &str) -> String {
    let made = json!({ "text": title, "workflow": "compra", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(world, cookie, Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    item["id"].as_str().expect("id").to_owned()
}

fn give(world: &World, user: &str, role: &str) {
    let roles = [role.to_owned(), brand::access::DEFAULT_ROLE.get().to_owned()];
    world.store.set_roles(&UserId(user.into()), "assigned", &roles).expect("role");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_for_a_role_reaches_only_its_members_is_claimed_once_and_three_are_approved_together() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/compra.ts", PURCHASE)], Vec::new()).await;
    let (ana, bia, caio, root) =
        (signed(&world, "ana"), signed(&world, "bia"), signed(&world, "caio"), signed(&world, "root"));
    give(&world, "bia", "controller");
    give(&world, "caio", "controller");
    give(&world, "root", brand::access::ADMIN_ROLE.get());
    let mut items = Vec::new();
    for title in ["Notebook", "Monitor", "Cadeira", "Mesa"] {
        items.push(bought(&world, &ana, title).await);
    }
    let seen = inbox_until(&world, &bia, 4, "approve").await;
    assert_eq!(seen[0]["assignedTo"], json!({ "kind": "role", "name": "controller" }), "{seen:?}");
    assert!(inbox(&world, &ana).await.is_empty(), "the owner is not a controller");
    assert!(inbox(&world, &root).await.is_empty(), "nor is the admin");
    let id = |item: &str| format!("{item}:approve");
    let (status, held) =
        send(&world, &bia, Method::POST, "/api/inbox/claim", Some(json!({ "id": id(&items[0]) }))).await;
    assert_eq!(status, StatusCode::OK, "{held}");
    let (status, refused) =
        send(&world, &caio, Method::POST, "/api/inbox/claim", Some(json!({ "id": id(&items[0]) }))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "claimed");
    let theirs = inbox(&world, &caio).await;
    let taken = theirs.iter().find(|entry| entry["id"] == id(&items[0]).as_str()).expect("still listed");
    assert_eq!(taken["claim"], json!({ "by": "bia", "at": taken["claim"]["at"], "mine": false }), "{taken}");
    let approve = json!({ "action": "approve" });
    let answer = json!({ "ask": id(&items[0]), "response": approve });
    assert_eq!(send(&world, &caio, Method::POST, "/api/inbox/respond", Some(answer)).await.0, StatusCode::CONFLICT);
    let path = format!("/api/items/{}/steps/approve/input", items[3]);
    let (status, body) = send(&world, &ana, Method::POST, &path, Some(json!({ "action": "approve" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the owner cannot approve for the controller: {body}");
    let three: Vec<String> = items[..3].iter().map(|item| id(item)).collect();
    let batch = json!({ "ids": three, "response": approve, "note": "dentro do teto" });
    let (status, results) = send(&world, &bia, Method::POST, "/api/inbox/batch", Some(batch)).await;
    assert_eq!(status, StatusCode::OK, "{results}");
    assert!(
        results.as_array().is_some_and(|all| all.len() == 3 && all.iter().all(|one| one["ok"] == true)),
        "{results}"
    );
    let left = inbox_until(&world, &caio, 1, "approve").await;
    assert_eq!(left[0]["id"], id(&items[3]).as_str());
    let handed = inbox_until(&world, &root, 3, "handoff").await;
    assert_eq!(handed[0]["assignedTo"], json!({ "kind": "admins", "name": "" }));
    assert!(inbox(&world, &bia).await.iter().all(|entry| entry["item"]["step"] != "handoff"));
    let item = world.handle.item(&domain::workflow::ItemId::from(items[0].as_str())).expect("read").expect("item");
    let answered = item.inputs.iter().find(|input| input.step == "approve").expect("answered");
    assert_eq!(answered.payload["note"], "dentro do teto");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_assignee_the_wait_stays_with_the_owner_and_a_release_frees_the_claim() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::new().await;
    let (ana, bia) = (signed(&world, "ana"), signed(&world, "bia"));
    give(&world, "bia", brand::access::ADMIN_ROLE.get());
    world.store.set_owner(store::ownership::CONNECTION, "c1", "ana").expect("owner");
    let made = json!({ "text": "Corrigir o login", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(&world, &ana, Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let seen = inbox_until(&world, &ana, 1, "approve").await;
    assert!(seen[0]["assignedTo"].is_null(), "{seen:?}");
    assert!(inbox(&world, &bia).await.is_empty(), "an admin does not see an unassigned wait of someone else");
    let id = seen[0]["id"].clone();
    let (status, _) = send(&world, &ana, Method::POST, "/api/inbox/claim", Some(json!({ "id": id }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inbox(&world, &ana).await[0]["claim"]["mine"], true);
    let (status, _) = send(&world, &bia, Method::POST, "/api/inbox/claim", Some(json!({ "id": id }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&world, &ana, Method::POST, "/api/inbox/release", Some(json!({ "id": id }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(inbox(&world, &ana).await[0]["claim"].is_null());
}

async fn claimed(world: &World, cookie: &str, id: &str) -> StatusCode {
    send(world, cookie, Method::POST, "/api/inbox/claim", Some(json!({ "id": id }))).await.0
}

async fn released(world: &World, cookie: &str, id: &str) -> StatusCode {
    send(world, cookie, Method::POST, "/api/inbox/release", Some(json!({ "id": id }))).await.0
}

async fn claims_left(world: &World, item: &str) -> Vec<String> {
    for _ in 0..400 {
        let all = world.store.inbox_claims().expect("claims");
        if all.iter().all(|held| held.item != item) {
            return all.into_iter().map(|held| held.target).collect();
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the claims of {item} stayed: {:?}", world.store.inbox_claims())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_frees_a_claim_a_lost_role_frees_it_too_and_an_ended_item_leaves_none() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/compra.ts", PURCHASE)], Vec::new()).await;
    let (ana, bia, caio, root) =
        (signed(&world, "ana"), signed(&world, "bia"), signed(&world, "caio"), signed(&world, "root"));
    give(&world, "bia", "controller");
    give(&world, "caio", "controller");
    give(&world, "root", brand::access::ADMIN_ROLE.get());
    let first = bought(&world, &ana, "Notebook").await;
    let second = bought(&world, &ana, "Monitor").await;
    inbox_until(&world, &bia, 2, "approve").await;
    let (one, two) = (format!("{first}:approve"), format!("{second}:approve"));
    assert_eq!(claimed(&world, &bia, &one).await, StatusCode::OK);
    assert_eq!(released(&world, &caio, &one).await, StatusCode::NO_CONTENT);
    assert_eq!(claimed(&world, &caio, &one).await, StatusCode::CONFLICT, "caio cannot free the claim of bia");
    assert_eq!(released(&world, &root, &one).await, StatusCode::NO_CONTENT);
    assert_eq!(claimed(&world, &caio, &one).await, StatusCode::OK, "the admin freed it");
    let member = [brand::access::DEFAULT_ROLE.get().to_owned()];
    world.store.set_roles(&UserId("caio".into()), "assigned", &member).expect("lost");
    assert!(inbox(&world, &bia).await.iter().all(|entry| entry["claim"].is_null()), "a lost role holds nothing");
    assert_eq!(claimed(&world, &bia, &one).await, StatusCode::OK);
    assert_eq!(claimed(&world, &bia, &two).await, StatusCode::OK);
    let (status, _) = send(&world, &ana, Method::POST, &format!("/api/items/{second}/cancel"), None).await;
    assert!(status.is_success(), "{status}");
    assert_eq!(claims_left(&world, &second).await, std::slice::from_ref(&one));
    let gone = store::Claim {
        target: "sumiu:approve".into(),
        item: "sumiu".into(),
        person: "bia".into(),
        name: "bia".into(),
        at: 0,
    };
    world.store.claim_inbox(&gone).expect("stale");
    assert_eq!(released(&world, &bia, "sumiu:approve").await, StatusCode::NO_CONTENT);
    assert!(world.store.inbox_claims().expect("claims").iter().all(|held| held.target != "sumiu:approve"));
}

const TIMED: &str = r#"
import { workflow, role } from "sdk";
import { approve } from "workflows/steps";

export default workflow({
  name: "prazo",
  steps: [approve({ text: "Aprovar a compra", assignTo: role("gerente"), sla: "24h", remind: ["4h"], escalate: [role("diretor")], onExpire: "fail" })],
});
"#;

const HOUR: u64 = 3_600_000;

fn millis(text: &Value) -> u64 {
    let at: jiff::Timestamp = text.as_str().expect("at").parse().expect("timestamp");
    u64::try_from(at.as_millisecond()).expect("after 1970")
}

async fn expired(world: &World, item: &str) -> Value {
    let item = domain::workflow::ItemId::from(item);
    for _ in 0..400 {
        let found = world.handle.item(&item).expect("read").expect("item");
        if let Some(run) = found.steps.iter().find(|run| run.id == "approve" && run.output["outcome"] == "expired") {
            return run.output.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the approval never expired")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unanswered_approval_climbs_to_the_next_role_after_its_sla_and_the_history_keeps_the_times() {
    server::force_auth_mode(server::AuthMode::Shared);
    let world = World::with(&[("workflows/prazo.ts", TIMED)], Vec::new()).await;
    let (ana, bia, dani) = (signed(&world, "ana"), signed(&world, "bia"), signed(&world, "dani"));
    give(&world, "bia", "gerente");
    give(&world, "dani", "diretor");
    let made = json!({ "text": "Notebook", "workflow": "prazo", "issue": null, "model": "auto", "attachments": [] });
    let (status, item) = send(&world, &ana, Method::POST, "/api/items", Some(made)).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let item = item["id"].as_str().expect("id").to_owned();
    let id = format!("{item}:approve");
    let seen = inbox_until(&world, &bia, 1, "approve").await;
    let delivered = millis(&seen[0]["sla"]["history"][0]["at"]);
    assert_eq!(millis(&seen[0]["sla"]["due"]), delivered + 24 * HOUR, "{seen:?}");
    assert_eq!(claimed(&world, &bia, &id).await, StatusCode::OK);
    assert_eq!(world.handle.tick_deadlines(delivered + 4 * HOUR).expect("tick"), 1);
    assert!(inbox(&world, &dani).await.is_empty(), "the director waits for the deadline");
    assert_eq!(world.handle.tick_deadlines(delivered + 24 * HOUR).expect("tick"), 1);
    let climbed = inbox_until(&world, &dani, 1, "approve").await;
    assert!(inbox(&world, &bia).await.is_empty(), "the request left the manager");
    assert_eq!(climbed[0]["assignedTo"], json!({ "kind": "role", "name": "diretor" }));
    assert!(climbed[0]["claim"].is_null(), "the claim of bia does not hold for the director");
    let history = climbed[0]["sla"]["history"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&str> = history.iter().filter_map(|mark| mark["kind"].as_str()).collect();
    assert_eq!(kinds, ["notified", "acked", "notified", "escalated"], "{history:?}");
    assert_eq!(history[1]["by"], "bia");
    assert_eq!(history[2]["reminder"], true);
    assert_eq!(millis(&history[3]["at"]), delivered + 24 * HOUR);
    assert_eq!(millis(&climbed[0]["sla"]["due"]), delivered + 48 * HOUR);
    assert_eq!(climbed[0]["sla"]["level"], 1);
    assert_eq!(world.handle.tick_deadlines(delivered + 48 * HOUR).expect("tick"), 1);
    assert_eq!(expired(&world, &item).await["error"], "expired");
}
