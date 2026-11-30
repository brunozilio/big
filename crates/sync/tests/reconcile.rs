#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use domain::workflow::WorkflowEvent;
use serde_json::json;
use support::{BATCH, FLAG, LINE_CONNECTION, MOVE, When, call, declared, harness, standard_item, wait};
use sync::{ReconcilePolicy, desired_of};

fn job(h: &support::Harness) -> domain::workflow::Reference {
    let desired = desired_of(&h.item("i1"), declared(json!({})));
    desired.of_kind("job").next().cloned().expect("job")
}

#[tokio::test]
async fn nothing_diverges_nothing_is_written() {
    let h = harness().await;
    standard_item(&h, "i1");
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!((report.items, report.corrections), (1, 0));
    assert!(h.sink.recorded().is_empty() && h.fake.writes().is_empty());
}

#[tokio::test]
async fn lost_events_are_caught_and_without_a_listener_the_local_status_is_reapplied() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.fake.world().tickets.insert("K-1".into(), ("Done".into(), false));
    h.fake.world().jobs.insert("J-7".into(), "shipped".into());
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 2, "{report:?}");
    let writes = h.fake.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, MOVE);
    assert_eq!(writes[0].1, json!({ "id": "K-1", "status": "Doing", "expected": "Done" }));
    assert_eq!(writes[0].2, "i1/reconcile/status");
    assert_eq!(h.fake.world().tickets["K-1"].0, "Doing");
    let found = job(&h);
    assert_eq!((found.state.as_deref(), found.done), (Some("shipped"), true));
    let mut actions = h.sink.reconciled();
    actions.sort();
    assert_eq!(actions, [("stage".into(), "observed".into()), ("status".into(), "reapplied".into())]);
    let again = h.sync.reconcile_now().await.unwrap();
    assert_eq!(again.corrections, 0);
    assert_eq!(h.fake.writes().len(), 1);
}

#[tokio::test]
async fn a_status_the_item_moves_while_the_desk_is_read_is_not_put_back() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "local" } })));
    h.fake.world().moving = Some((h.store.clone(), domain::workflow::ItemId::from("i1"), "Done".into()));
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 0, "{report:?}");
    assert!(h.fake.writes().is_empty());
    assert_eq!(h.fake.world().tickets["K-1"].0, "Done");
    assert_eq!(h.item("i1").status.as_deref(), Some("Done"));
}

fn adopting(h: &support::Harness) {
    standard_item(h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "remote" } })));
    h.fake.world().tickets.insert("K-1".into(), ("Done".into(), false));
}

#[tokio::test]
async fn a_status_the_item_moves_between_the_check_and_the_write_is_not_overwritten() {
    let h = harness().await;
    adopting(&h);
    h.sink.writes_between("i1", &[WorkflowEvent::StatusSet("Review".into())]);
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!((report.corrections, report.overtaken), (0, 1), "{report:?}");
    assert_eq!(h.item("i1").status.as_deref(), Some("Review"));
    assert!(h.sink.reconciled().is_empty());
}

#[tokio::test]
async fn an_unrelated_write_between_the_check_and_the_write_only_makes_it_try_again() {
    let h = harness().await;
    adopting(&h);
    h.sink.writes_between("i1", &[WorkflowEvent::Named { title: "novo".into() }]);
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!((report.corrections, report.overtaken), (1, 0), "{report:?}");
    let item = h.item("i1");
    assert_eq!(item.status.as_deref(), Some("Done"));
    assert_eq!(h.sink.reconciled(), [("status".into(), "adopted".into())]);
}

#[tokio::test(start_paused = true)]
async fn a_status_the_item_moves_while_the_desk_is_written_is_looked_at_again_soon() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "local" } })));
    h.fake.world().tickets.insert("K-1".into(), ("Blocked".into(), false));
    h.fake.world().overtaking = Some((h.store.clone(), domain::workflow::ItemId::from("i1"), "Review".into()));
    let (report, _) = h.sync.tick().await.unwrap();
    let done = report.reconciled.unwrap();
    assert_eq!((done.corrections, done.overtaken), (1, 1), "{done:?}");
    assert_eq!(h.fake.world().tickets["K-1"].0, "Doing", "the write was already on its way");
    tokio::time::advance(h.sync.config().fast_poll).await;
    let (again, _) = h.sync.tick().await.unwrap();
    assert_eq!(again.reconciled.map(|done| done.corrections), Some(1));
    assert_eq!(h.fake.world().tickets["K-1"].0, "Review");
}

#[tokio::test]
async fn a_status_still_being_sent_is_not_put_back() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "local" } })));
    let key = domain::effect::IdempotencyKey::new("i1", "s", None, 9, 1);
    let effect = domain::effect::Effect::StatusSet { name: "Done".into() };
    h.add("i1", &[WorkflowEvent::EffectRequested(domain::effect::EffectRequest::new(key, effect))]);
    h.add("i1", &[WorkflowEvent::StatusSet("Done".into())]);
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 0, "{report:?}");
    assert!(h.fake.writes().is_empty());
}

#[tokio::test]
async fn a_status_changed_by_a_person_goes_to_the_workflow_when_a_rule_listens() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.sink.trigger_on("desk.status.changed");
    h.fake.world().tickets.insert("K-1".into(), ("Blocked".into(), false));
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 1);
    let triggered = h.sink.triggered();
    assert_eq!(triggered.len(), 1);
    assert_eq!(triggered[0].subject, "K-1");
    assert_eq!(
        (triggered[0].data["from"].clone(), triggered[0].data["to"].clone()),
        (json!("Doing"), json!("Blocked"))
    );
    assert!(h.fake.writes().is_empty());
    assert_eq!(h.sink.reconciled(), [("status".into(), "event".into())]);
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
    assert_eq!(h.sink.triggered().len(), 1);
}

#[tokio::test]
async fn the_workflow_can_adopt_the_remote_status_and_the_impediment_stays_local() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "remote" } })));
    h.fake.world().tickets.insert("K-1".into(), ("Done".into(), true));
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 2);
    assert_eq!(h.item("i1").status.as_deref(), Some("Done"));
    let writes = h.fake.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!((writes[0].0.as_str(), writes[0].1.clone()), (FLAG, json!({ "id": "K-1", "on": false })));
    assert!(!h.fake.world().tickets["K-1"].1);
    let mut actions = h.sink.reconciled();
    actions.sort();
    assert_eq!(actions, [("flag".into(), "reapplied".into()), ("status".into(), "adopted".into())]);
}

#[tokio::test]
async fn a_local_impediment_lost_remotely_is_put_back_with_its_reason() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.add("i1", &[WorkflowEvent::ImpedimentSet { on: true, reason: Some("stuck".into()) }]);
    h.sync.reconcile_now().await.unwrap();
    assert_eq!(h.fake.writes()[0].1, json!({ "id": "K-1", "on": true, "reason": "stuck" }));
}

#[tokio::test]
async fn a_reference_closed_outside_wakes_whoever_waits_for_it_and_then_is_left_alone() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.sink.wait_on("J-7");
    h.fake.world().jobs.insert("J-7".into(), "closed".into());
    h.sync.reconcile_now().await.unwrap();
    let delivered = h.sink.delivered();
    assert_eq!(delivered.len(), 1);
    assert_eq!((delivered[0].kind.as_str(), delivered[0].connection.as_str()), ("line.job.closed", LINE_CONNECTION));
    assert_eq!(delivered[0].data["done"], true);
    assert_eq!(h.sink.reconciled(), [("stage".into(), "event".into())]);
    h.sync.reconcile_now().await.unwrap();
    assert_eq!(h.sink.delivered().len(), 1);
}

#[tokio::test]
async fn a_state_the_workflow_does_not_name_raises_no_event() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "stage": { "event": { "closed": "line.job.closed" } } })));
    h.fake.world().jobs.insert("J-7".into(), "review".into());
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
}

fn batch_reads(h: &support::Harness) -> usize {
    h.fake.world().calls.iter().filter(|(action, _, _)| action == BATCH).count()
}

#[tokio::test]
async fn a_reference_read_only_while_waiting_resolves_the_wait_even_if_its_event_was_lost() {
    let h = harness().await;
    standard_item(&h, "i1");
    let reference = json!({ "kind": "batch", "subject": "B-42" });
    let mut events = call("i1", 2, "line.run", LINE_CONNECTION, json!({}), json!({ "reference": reference })).to_vec();
    h.add("i1", &events);
    h.fake.world().batches_of.insert("B-42".into(), "passed".into());
    h.sync.reconcile_now().await.unwrap();
    assert_eq!(batch_reads(&h), 0, "nothing waits yet");
    events = vec![wait("i1", 3, "line.batch.finished", json!({ "subject": "B-42" }))];
    h.add("i1", &events);
    h.sink.wait_on("B-42");
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 1);
    let delivered = h.sink.delivered();
    assert_eq!(delivered.len(), 1);
    assert_eq!(
        (delivered[0].kind.as_str(), delivered[0].data["state"].clone()),
        ("line.batch.finished", json!("passed"))
    );
}

#[tokio::test]
async fn ended_items_are_not_reconciled() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.add("i1", &[WorkflowEvent::Finished { output: json!(null), delivered: None }]);
    h.fake.world().tickets.insert("K-1".into(), ("Done".into(), false));
    assert_eq!(h.sync.reconcile_now().await.unwrap().items, 0);
}

#[tokio::test]
async fn a_value_only_the_workflow_declares_is_compared_and_adopted_then_settles() {
    let h = harness().await;
    standard_item(&h, "i1");
    let done = domain::workflow::StepState::Passed;
    let output = json!({ "size": "small" });
    h.add("i1", &[WorkflowEvent::StepFinished { step: "plan".into(), branch: None, state: done, output }]);
    let read = json!({ "action": "desk.ticket", "args": { "id": "$subject" } });
    let size = json!({ "on": "ticket", "read": read, "remote": "/fields/size", "local": "/size", "rule": "remote" });
    h.view.set_policy("flow", declared(json!({ "size": size })));
    h.fake.world().fields.insert("K-1".into(), json!({ "size": "large" }));
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!(report.corrections, 1, "{report:?}");
    assert_eq!(h.sink.reconciled(), [("size".into(), "adopted".into())]);
    let item = h.item("i1");
    let seen: Vec<_> = item.observed.values().filter(|seen| seen.kind == "desk.size.changed").collect();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].data["to"], "large");
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
    let calls = h.fake.world().calls.iter().filter(|(action, _, _)| action == "desk.ticket").count();
    assert_eq!(calls, 2, "one read per reference and pass, shared by the fields that read the same");
}

#[tokio::test]
async fn a_value_kept_local_is_reapplied_through_the_call_it_names() {
    let h = harness().await;
    standard_item(&h, "i1");
    let read = json!({ "action": "desk.ticket", "args": { "id": "$subject" } });
    let reapply = json!({ "action": MOVE, "args": { "id": "$subject", "field": "$field", "value": "$local" } });
    let size = json!({ "on": "ticket", "read": read, "remote": "/fields/size", "local": "/sources/0/subject", "rule": "local", "reapply": reapply });
    h.view.set_policy("flow", declared(json!({ "size": size })));
    h.fake.world().fields.insert("K-1".into(), json!({ "size": "other" }));
    h.sync.reconcile_now().await.unwrap();
    let writes = h.fake.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1, json!({ "id": "K-1", "field": "size", "value": "K-1", "expected": "Doing" }));
    assert_eq!(writes[0].2, "i1/reconcile/size");
}

#[tokio::test]
async fn a_field_left_out_of_the_declaration_is_never_reconciled() {
    let h = harness().await;
    standard_item(&h, "i1");
    let flag = support::fields()["flag"].clone();
    h.view.set_policy("flow", ReconcilePolicy::from_workflow(&json!({ "flag": flag })));
    h.fake.world().tickets.insert("K-1".into(), ("Done".into(), false));
    h.fake.world().jobs.insert("J-7".into(), "shipped".into());
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
    assert!(h.fake.writes().is_empty());
}

fn size(rule: &str) -> serde_json::Value {
    let read = json!({ "action": "desk.ticket", "args": { "id": "$subject" } });
    let reapply = json!({ "action": MOVE, "args": { "id": "$subject", "value": "$local" } });
    json!({ "on": "ticket", "read": read, "remote": "/fields/size", "local": "/size", "rule": rule, "reapply": reapply })
}

fn planned(size: &str) -> WorkflowEvent {
    let output = json!({ "size": size });
    let state = domain::workflow::StepState::Passed;
    WorkflowEvent::StepFinished { step: "plan".into(), branch: None, state, output }
}

#[tokio::test]
async fn a_value_the_item_changes_while_the_desk_is_read_is_neither_put_back_nor_adopted_over() {
    for rule in ["local", "remote", "event"] {
        let h = harness().await;
        standard_item(&h, "i1");
        h.add("i1", &[planned("small")]);
        h.view.set_policy("flow", declared(json!({ "size": size(rule) })));
        h.fake.world().fields.insert("K-1".into(), json!({ "size": "large" }));
        h.fake.world().during = Some((h.store.clone(), "i1".into(), vec![planned("large")]));
        let report = h.sync.reconcile_now().await.unwrap();
        assert_eq!(report.corrections, 0, "{rule}: {report:?}");
        assert!(h.fake.writes().is_empty(), "{rule}");
        assert!(h.item("i1").observed.is_empty(), "{rule}");
        assert!(h.sink.delivered().is_empty(), "{rule}");
    }
}

#[tokio::test]
async fn a_value_still_being_sent_by_the_call_that_reapplies_it_is_not_put_back() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.add("i1", &[planned("small")]);
    h.view.set_policy("flow", declared(json!({ "size": size("local") })));
    h.fake.world().fields.insert("K-1".into(), json!({ "size": "large" }));
    let [asked, _] = support::call("i1", 9, MOVE, "desk", json!({ "id": "K-1" }), json!({}));
    h.add("i1", &[asked]);
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
    assert!(h.fake.writes().is_empty());
}

#[tokio::test]
async fn a_state_the_item_learns_while_the_reference_is_read_is_not_replaced_by_the_older_one() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.view.set_policy("flow", declared(json!({ "stage": { "rule": "remote" } })));
    h.fake.world().jobs.insert("J-7".into(), "review".into());
    let newer = json!({ "state": "shipped" });
    let seen = domain::workflow::Observed {
        id: "e1".into(),
        connection: LINE_CONNECTION.into(),
        kind: "line.job.shipped".into(),
        subject: "J-7".into(),
        data: newer,
        at: 10,
        aliases: Vec::new(),
        capability: String::new(),
    };
    let seen = vec![WorkflowEvent::ExternalObserved(seen)];
    h.fake.world().during = Some((h.store.clone(), "i1".into(), seen));
    assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 0);
    assert!(!h.item("i1").observed.values().any(|seen| seen.data["reconciled"] == true));
}

fn edited(h: &support::Harness, rule: &str, when: When) {
    standard_item(h, "i1");
    h.view.set_policy("flow", declared(json!({ "status": { "rule": rule } })));
    let mut world = h.fake.world();
    world.tickets.insert("K-1".into(), ("Blocked".into(), false));
    world.edited = Some((when, "Review".into()));
}

#[tokio::test(start_paused = true)]
async fn an_edit_between_the_read_and_the_write_is_kept_and_looked_at_again_soon() {
    for rule in ["local", "event"] {
        let h = harness().await;
        edited(&h, rule, When::BeforeTheWrite);
        let (report, _) = h.sync.tick().await.unwrap();
        let done = report.reconciled.unwrap();
        assert_eq!((done.corrections, done.overtaken, done.errors.len()), (0, 1, 0), "{rule}: {done:?}");
        assert_eq!(h.fake.world().tickets["K-1"].0, "Review", "{rule}: what the person wrote stays");
        assert!(h.sink.reconciled().is_empty(), "{rule}");
        tokio::time::advance(h.sync.config().fast_poll).await;
        let (again, _) = h.sync.tick().await.unwrap();
        assert_eq!(again.reconciled.map(|done| done.corrections), Some(1), "{rule}");
        assert_eq!(h.fake.writes()[1].1["expected"], "Review", "{rule}: the next write starts from the fresh read");
    }
}

#[tokio::test]
async fn a_conflict_of_a_write_that_carried_no_condition_is_still_an_error() {
    let h = harness().await;
    edited(&h, "local", When::BeforeTheWrite);
    let bare = json!({ "action": FLAG, "args": { "id": "$subject", "on": true } });
    h.view.set_policy("flow", declared(json!({ "status": { "rule": "local", "reapply": bare } })));
    h.fake.world().refuses = true;
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!((report.overtaken, report.errors.len()), (0, 1), "{report:?}");
}

#[tokio::test]
async fn an_edit_made_during_the_write_is_told_to_the_workflow_and_kept_in_the_log() {
    let h = harness().await;
    edited(&h, "event", When::DuringTheWrite);
    h.sync.reconcile_now().await.unwrap();
    let actions: Vec<String> = h.sink.reconciled().into_iter().map(|(_, action)| action).collect();
    assert_eq!(actions, ["reapplied", "overwritten"]);
    let item = h.item("i1");
    let seen: Vec<_> = item.observed.values().filter(|seen| seen.data["overwritten"] == true).collect();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].kind.as_str(), &seen[0].data["to"]), ("desk.status.changed", &json!("Review")));
    assert_eq!((&seen[0].data["from"], &seen[0].data["author"]), (&json!("Doing"), &json!("Ana")));
    assert_eq!(item.status.as_deref(), Some("Doing"));
}

#[tokio::test]
async fn an_edit_the_rule_says_to_overwrite_is_only_kept_in_the_log() {
    let h = harness().await;
    edited(&h, "local", When::DuringTheWrite);
    h.sync.reconcile_now().await.unwrap();
    let actions: Vec<String> = h.sink.reconciled().into_iter().map(|(_, action)| action).collect();
    assert_eq!(actions, ["reapplied", "overwritten"]);
    assert!(h.item("i1").observed.is_empty() && h.sink.delivered().is_empty());
}

#[tokio::test]
async fn an_announcement_is_not_made_when_the_item_changes_right_before_it() {
    for listens in ["wait", "trigger"] {
        let h = harness().await;
        standard_item(&h, "i1");
        match listens {
            "wait" => h.sink.wait_on("K-1"),
            _ => h.sink.trigger_on("desk.status.changed"),
        }
        h.fake.world().tickets.insert("K-1".into(), ("Blocked".into(), false));
        h.sink.writes_between("i1", &[WorkflowEvent::StatusSet("Review".into())]);
        let report = h.sync.reconcile_now().await.unwrap();
        assert_eq!((report.corrections, report.overtaken), (0, 1), "{listens}: {report:?}");
        assert!(h.sink.delivered().is_empty() && h.sink.triggered().is_empty(), "{listens}");
        assert!(h.sink.reconciled().is_empty(), "{listens}");
        assert_eq!(h.sync.reconcile_now().await.unwrap().corrections, 1, "{listens}: the fresh difference is told");
        let told: Vec<_> = h.sink.delivered().into_iter().chain(h.sink.triggered()).collect();
        assert_eq!((told.len(), &told[0].data["from"]), (1, &json!("Review")), "{listens}");
    }
}

#[tokio::test]
async fn an_unrelated_write_before_the_announcement_only_makes_it_try_again() {
    let h = harness().await;
    standard_item(&h, "i1");
    h.sink.wait_on("K-1");
    h.fake.world().tickets.insert("K-1".into(), ("Blocked".into(), false));
    h.sink.writes_between("i1", &[WorkflowEvent::Named { title: "novo".into() }]);
    let report = h.sync.reconcile_now().await.unwrap();
    assert_eq!((report.corrections, report.overtaken), (1, 0), "{report:?}");
    assert_eq!(h.sink.delivered().len(), 1);
}
