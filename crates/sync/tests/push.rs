#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use domain::effect::{Effect, EffectRequest, IdempotencyKey};
use serde_json::json;
use support::{DESK_CONNECTION, FLAG, LINE_CONNECTION, MOVE, call, created, declared, harness, standard_item};
use sync::{Pushed, ReconcilePolicy, push};

fn key() -> IdempotencyKey {
    IdempotencyKey::new("i1", "review", None, 4, 1)
}

fn status(name: &str) -> EffectRequest {
    EffectRequest::new(key(), Effect::StatusSet { name: name.into() })
}

#[tokio::test]
async fn a_status_set_goes_through_the_declared_call_of_each_reference_with_the_effect_key() {
    let h = harness().await;
    standard_item(&h, "i1");
    let connectors = h.sync_connectors();
    let pushed = push(&connectors, &h.store, &h.item("i1"), &status("Review"), declared(json!({}))).await.unwrap();
    assert_eq!(pushed, Pushed::Done(vec![json!({ "ref": "K-1", "status": "Review", "changed": true })]));
    let again = push(&connectors, &h.store, &h.item("i1"), &status("Review"), declared(json!({}))).await.unwrap();
    assert_eq!(again, Pushed::Done(vec![json!({ "ref": "K-1", "status": "Review", "changed": false })]));
    assert_eq!(h.fake.writes()[0], (MOVE.into(), json!({ "id": "K-1", "status": "Review" }), key().to_string()));
}

#[tokio::test]
async fn an_impediment_carries_its_reason_to_the_reference_a_call_declared() {
    let h = harness().await;
    let mut events = vec![created("i1", json!({}))];
    let made =
        json!({ "ref": "P-3", "reference": { "kind": "ticket", "subject": "P-3", "connection": DESK_CONNECTION } });
    events.extend(call("i1", 1, "desk.open", DESK_CONNECTION, json!({}), made));
    h.add("i1", &events);
    let connectors = h.sync_connectors();
    let request = EffectRequest::new(key(), Effect::ImpedimentSet { on: true, reason: Some("waiting".into()) });
    let pushed = push(&connectors, &h.store, &h.item("i1"), &request, declared(json!({}))).await.unwrap();
    assert_eq!(pushed, Pushed::Done(vec![json!({ "on": true })]));
    assert_eq!(
        h.fake.writes()[0],
        (FLAG.into(), json!({ "id": "P-3", "on": true, "reason": "waiting" }), key().to_string())
    );
    let cleared = EffectRequest::new(key(), Effect::ImpedimentSet { on: false, reason: None });
    let pushed = push(&connectors, &h.store, &h.item("i1"), &cleared, declared(json!({}))).await.unwrap();
    assert_eq!(pushed, Pushed::Done(vec![json!({ "on": false })]));
}

#[tokio::test]
async fn nothing_declared_no_reference_no_connection_and_other_effects_are_not_pushed() {
    let h = harness().await;
    h.add("bare", &[created("bare", json!({}))]);
    let connectors = h.sync_connectors();
    let bare = push(&connectors, &h.store, &h.item("bare"), &status("Doing"), declared(json!({}))).await.unwrap();
    assert_eq!(bare, Pushed::NoReference);
    standard_item(&h, "i1");
    let silent =
        push(&connectors, &h.store, &h.item("i1"), &status("Doing"), ReconcilePolicy::default()).await.unwrap();
    assert_eq!(silent, Pushed::NotSynced);
    let exec = EffectRequest::new(key(), Effect::Exec { command: "true".into(), cwd: None });
    assert_eq!(
        push(&connectors, &h.store, &h.item("i1"), &exec, declared(json!({}))).await.unwrap(),
        Pushed::NotSynced
    );
    h.store.delete_connection(DESK_CONNECTION).unwrap();
    let none = push(&connectors, &h.store, &h.item("i1"), &status("Doing"), declared(json!({}))).await.unwrap();
    assert_eq!(none, Pushed::NoConnection("desk".into()));
    assert!(h.store.connection(LINE_CONNECTION).unwrap().is_some());
    assert!(h.fake.writes().is_empty());
}
