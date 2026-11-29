use domain::connection::{Capability, ConnectionId, ProviderKey};
use domain::effect::{Call, EffectRequest, IdempotencyKey};
use domain::workflow::{Observed, StepState, WorkflowEvent, replay};
use serde_json::json;

use super::*;
use crate::policy::DeclaredField;

fn created(input: Value) -> WorkflowEvent {
    WorkflowEvent::ItemCreated { id: ItemId::from("i1"), workflow: "flow".into(), parent: None, input }
}

fn call(seq: u64, action: &str, value: Value) -> [WorkflowEvent; 2] {
    let key = IdempotencyKey::new("i1", "s", None, seq, 1);
    let effect = Effect::ConnectorCall(Call {
        capability: action.split('.').next().unwrap_or_default().into(),
        action: action.into(),
        connection: None,
        args: json!({}),
        operation: None,
    });
    [
        WorkflowEvent::EffectRequested(EffectRequest::new(key.clone(), effect)),
        WorkflowEvent::EffectResolved { key, outcome: EffectOutcome::Ok { value } },
    ]
}

fn wait(seq: u64, kind: &str, filter: Value) -> WorkflowEvent {
    let key = IdempotencyKey::new("i1", "s", None, seq, 1);
    WorkflowEvent::EffectRequested(EffectRequest::new(
        key,
        Effect::WaitEvent { kind: kind.into(), filter, timeout: None },
    ))
}

fn connection(id: &str, capabilities: &[&str]) -> Connection {
    Connection {
        id: ConnectionId::from(id),
        provider: ProviderKey::from("p"),
        label: id.into(),
        account: String::new(),
        capabilities: capabilities.iter().map(|c| Capability::from(*c)).collect(),
    }
}

fn seen(subject: &str, data: Value) -> WorkflowEvent {
    WorkflowEvent::ExternalObserved(Observed {
        id: format!("e-{subject}"),
        connection: "line".into(),
        kind: "line.job.moved".into(),
        subject: subject.into(),
        data,
        at: 5,
        aliases: Vec::new(),
        capability: "line".into(),
    })
}

#[test]
fn references_come_from_the_sources_declared_call_results_and_step_outputs() {
    let mut events =
        vec![created(json!({ "sources": [{ "kind": "ticket", "subject": "T-1", "connection": "desk" }] }))];
    events.extend(call(
        1,
        "line.start",
        json!({ "reference": { "kind": "job", "subject": "J-7", "state": "queued", "connection": "line" } }),
    ));
    events.extend(call(2, "line.peek", json!({ "state": "running" })));
    events.push(WorkflowEvent::StepFinished {
        step: "s".into(),
        branch: None,
        state: StepState::Passed,
        output: json!({ "references": [{ "kind": "job", "subject": "J-8" }, { "kind": "job", "subject": "J-7", "url": "u" }] }),
    });
    let desired = desired_of(&replay(&events), ReconcilePolicy::default());
    assert_eq!(desired.subjects(), ["T-1", "J-7", "J-8"]);
    assert_eq!(desired.references[1].state.as_deref(), Some("queued"));
    assert_eq!(desired.references[1].url.as_deref(), Some("u"));
    assert!(desired.uses("desk") && desired.uses("line") && !desired.uses("other"));
    assert_eq!(desired.of_kind("job").count(), 2);
}

#[test]
fn events_seen_later_move_the_known_state_and_a_declared_end_closes_the_reference() {
    let mut events =
        vec![created(json!({ "sources": [{ "kind": "job", "subject": "J-1" }, { "kind": "job", "subject": "J-2" }] }))];
    events.push(seen("J-1", json!({ "state": "over" })));
    events.push(seen("J-2", json!({ "state": "paused", "done": false })));
    let policy = ReconcilePolicy::default().with(
        "stage",
        DeclaredField {
            on: "job".into(),
            local: "state".into(),
            done: vec!["over".into()],
            ..DeclaredField::default()
        },
    );
    let desired = desired_of(&replay(&events), policy);
    assert_eq!(desired.references[0].state.as_deref(), Some("over"));
    assert!(desired.references[0].done);
    assert_eq!((desired.references[1].state.as_deref(), desired.references[1].done), (Some("paused"), false));
}

#[test]
fn a_pending_wait_counts_for_the_connection_it_listens_to() {
    let events = vec![created(json!({})), wait(1, "line.job.over", json!({ "subject": "J-1", "connection": "line" }))];
    let desired = desired_of(&replay(&events), ReconcilePolicy::default());
    assert!(desired.waits_on(&connection("line", &["line"])));
    assert!(!desired.waits_on(&connection("other", &["line"])));
    assert!(desired.waits_for("line", "x") && desired.waits_for("desk", "J-1") && !desired.waits_for("desk", "x"));
}

#[test]
fn a_declared_value_is_read_from_the_newest_output_and_an_adopted_change_wins() {
    let mut events = vec![created(json!({ "size": 1 }))];
    events.push(WorkflowEvent::StepFinished {
        step: "s".into(),
        branch: None,
        state: StepState::Passed,
        output: json!({ "size": 2 }),
    });
    let policy = ReconcilePolicy::default()
        .with("size", DeclaredField { on: "ticket".into(), local: "/size".into(), ..DeclaredField::default() });
    assert_eq!(desired_of(&replay(&events), policy.clone()).values.get("size"), Some(&json!(2)));
    events.push(seen("T-1", json!({ "field": "size", "to": 5, "reconciled": true })));
    assert_eq!(desired_of(&replay(&events), policy).values.get("size"), Some(&json!(5)));
}
