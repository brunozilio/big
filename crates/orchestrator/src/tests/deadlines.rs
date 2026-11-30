use domain::calendar::Calendar;
use domain::effect::{Effect, EffectOutcome};
use domain::workflow::{Assignee, BusinessHours, Mark, StepState};
use jiff::tz::TimeZone;
use serde_json::json;

use super::*;

const HOUR: u64 = 3_600_000;

const TIMED: &str = r#"
import { workflow, role } from "sdk";
import { approve } from "workflows/steps";
export default workflow({
  name: "prazo",
  steps: [approve({ text: "Aprovar a compra", assignTo: role("gerente"), sla: "24h", remind: ["4h"], escalate: [role("diretor")], onExpire: "fail" })],
});
"#;

const BUSINESS: &str = r#"
import { workflow } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "uteis", steps: [approve({ sla: "1d", calendar: true })] });
"#;

const WALL: &str = r#"
import { workflow } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "corrido", steps: [approve({ sla: "1d" })] });
"#;

const PLAIN: &str = r#"
import { workflow } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "simples", steps: [approve({ waitTimeout: 3600000 })] });
"#;

fn notified_at(item: &WorkItem) -> u64 {
    let deadline = item.deadlines.values().next().expect("deadline");
    match deadline.history.first() {
        Some(Mark::Notified { at, .. }) => *at,
        other => panic!("the first mark is the delivery: {other:?}"),
    }
}

fn assigned(item: &WorkItem) -> Option<Assignee> {
    item.steps.iter().find(|run| run.id == "approve").and_then(|run| run.assign.clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_answer_the_request_is_reminded_climbs_to_the_next_role_and_then_expires() {
    let world = World::new();
    world.workflow("prazo", TIMED);
    let kernel = world.start().await;
    let id = kernel.create_item("prazo", json!({ "title": "Notebook" })).expect("item");
    let waiting = until(&kernel, &id, |item| !item.deadlines.is_empty()).await;
    let at = notified_at(&waiting);
    let deadline = waiting.deadlines.values().next().expect("deadline");
    assert_eq!((deadline.due, deadline.reminders.clone()), (at + 24 * HOUR, vec![at + 4 * HOUR]));
    assert_eq!(kernel.tick_deadlines(at + HOUR).expect("tick"), 0);
    assert_eq!(kernel.tick_deadlines(at + 4 * HOUR).expect("tick"), 1);
    assert_eq!(kernel.tick_deadlines(at + 5 * HOUR).expect("tick"), 0, "a reminder goes once");
    assert!(kernel.acknowledge(&id, "approve", "bia").expect("ack"));
    assert!(!kernel.acknowledge(&id, "approve", "bia").expect("ack"), "the first ack is the proof");
    assert_eq!(kernel.tick_deadlines(at + 24 * HOUR).expect("tick"), 1);
    let climbed = kernel.item(&id).expect("read").expect("item");
    assert_eq!(assigned(&climbed), Some(Assignee::Role("diretor".into())));
    let deadline = climbed.deadlines.values().next().expect("deadline");
    assert_eq!((deadline.level, deadline.due, deadline.acked), (1, at + 48 * HOUR, false));
    assert_eq!(kernel.tick_deadlines(at + 48 * HOUR).expect("tick"), 1);
    let failed =
        until(&kernel, &id, |item| item.steps.iter().any(|run| run.id == "approve" && run.state == StepState::Failed))
            .await;
    let run = failed.steps.iter().find(|run| run.id == "approve").expect("run");
    assert_eq!(
        (&run.output["outcome"], &run.output["error"]),
        (&json!("expired"), &json!("expired")),
        "{}",
        run.output
    );
    assert!(failed.deadlines.is_empty(), "the finished step drops its clock");
    let shown: Vec<serde_json::Value> = climbed.deadlines.values().flat_map(|deadline| &deadline.history).map(|mark| json!(mark)).collect();
    assert_eq!(
        shown,
        [
            json!({ "kind": "notified", "at": at, "to": { "role": "gerente" } }),
            json!({ "kind": "notified", "at": at + 4 * HOUR, "to": { "role": "gerente" }, "reminder": true }),
            json!({ "kind": "acked", "at": shown[2]["at"], "by": "bia" }),
            json!({ "kind": "escalated", "at": at + 24 * HOUR, "to": { "role": "diretor" } }),
        ]
    );
    let logged = kernel.shared.store.events(&id, 0).expect("events");
    let lapsed: Vec<u64> = logged
        .iter()
        .filter_map(|(_, event)| match event {
            domain::workflow::WorkflowEvent::Expired { at, .. } => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(lapsed, [at + 48 * HOUR]);
}

const PICKY: &str = r#"
import { workflow, role } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "exigente", steps: [approve({ assignTo: role("gerente"), sla: "24h", remind: ["20h"], escalate: [role("diretor"), role("ceo")] })] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_answer_after_the_escalation_keeps_the_deadline_and_the_new_assignee() {
    let world = World::new();
    world.workflow("exigente", PICKY);
    let kernel = world.start().await;
    let id = kernel.create_item("exigente", json!({})).expect("item");
    let at = notified_at(&until(&kernel, &id, |item| !item.deadlines.is_empty()).await);
    assert_eq!(kernel.tick_deadlines(at + 24 * HOUR).expect("tick"), 1);
    let first = kernel.item(&id).expect("read").expect("item");
    let old = first.deadlines.values().next().expect("deadline").effect.clone();
    kernel.human_input(&id, "approve", "talvez", json!({})).expect("answer");
    let again = until(&kernel, &id, |item| {
        item.waiting_human() && item.deadlines.values().any(|deadline| deadline.effect != old)
    })
    .await;
    let deadline = again.deadlines.values().next().expect("deadline");
    assert_eq!((deadline.level, deadline.due), (1, at + 48 * HOUR), "the clock is not reset");
    assert_eq!(assigned(&again), Some(Assignee::Role("diretor".into())), "the request does not go back");
    let kinds: Vec<serde_json::Value> = deadline.history.iter().map(|mark| json!(mark)["kind"].clone()).collect();
    assert_eq!(kinds, ["notified", "escalated", "acked", "notified"]);
    assert_eq!(json!(deadline.history[3])["to"], json!({ "role": "diretor" }));
    assert_eq!(kernel.tick_deadlines(at + 30 * HOUR).expect("tick"), 0, "the reminder of the first level is gone");
    assert_eq!(kernel.tick_deadlines(at + 48 * HOUR).expect("tick"), 1);
    let climbed = kernel.item(&id).expect("read").expect("item");
    assert_eq!(assigned(&climbed), Some(Assignee::Role("ceo".into())));
    assert_eq!(climbed.deadlines.values().next().expect("deadline").level, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_clock_counts_wall_hours_by_default() {
    let world = World::new();
    world.workflow("corrido", WALL);
    let kernel = world.start().await;
    let id = kernel.create_item("corrido", json!({})).expect("item");
    let waiting = until(&kernel, &id, |item| !item.deadlines.is_empty()).await;
    let at = notified_at(&waiting);
    assert_eq!(waiting.deadlines.values().next().expect("deadline").due, at + 24 * HOUR);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declared_calendar_counts_business_hours() {
    let world = World::new();
    world.workflow("uteis", BUSINESS);
    let kernel = world.start().await;
    let id = kernel.create_item("uteis", json!({})).expect("item");
    let waiting = until(&kernel, &id, |item| !item.deadlines.is_empty()).await;
    let at = notified_at(&waiting);
    let expected = BusinessHours::of(Calendar::default(), TimeZone::UTC).after(at, 24 * HOUR);
    assert_eq!(waiting.deadlines.values().next().expect("deadline").due, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_without_an_sla_keeps_no_clock_and_the_tick_leaves_it_alone() {
    let world = World::new();
    world.workflow("simples", PLAIN);
    let kernel = world.start().await;
    let id = kernel.create_item("simples", json!({})).expect("item");
    let timed = |item: &WorkItem| item.timers.keys().any(|timer| timer.starts_with("timeout:"));
    let waiting = until(&kernel, &id, |item| item.waiting_human() && timed(item)).await;
    assert!(waiting.deadlines.is_empty());
    let sla = waiting.effects.values().find_map(|entry| match &entry.request.effect {
        Effect::WaitHuman { sla, .. } => Some(sla.clone()),
        _ => None,
    });
    assert_eq!(sla, Some(None));
    assert_eq!(kernel.tick_deadlines(u64::MAX).expect("tick"), 0);
    assert!(!kernel.acknowledge(&id, "approve", "bia").expect("ack"));
    assert_eq!(kernel.item(&id).expect("read").expect("item").version, waiting.version);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_timer_that_comes_after_the_answer_is_not_set() {
    let world = World::new();
    world.workflow("simples", PLAIN);
    let kernel = world.start().await;
    let id = kernel.create_item("simples", json!({})).expect("item");
    let timed = |item: &WorkItem| item.timers.keys().any(|timer| timer.starts_with("timeout:"));
    let waiting = until(&kernel, &id, |item| item.waiting_human() && timed(item)).await;
    let key = waiting.effects.values().find(|entry| matches!(entry.request.effect, Effect::WaitHuman { .. }));
    let key = key.expect("the wait").request.key.clone();
    let set = |name: &str| {
        crate::effects::timer(&kernel.shared, &id, (&key, name), std::time::Duration::from_secs(60)).expect("timer")
    };
    let first = set("late");
    assert!(first.is_some());
    assert_eq!(set("late"), first, "a timer already set keeps its time");
    let late = kernel.shared.resolve(&id, &key, EffectOutcome::Ok { value: json!({ "approved": true }) });
    assert!(late.expect("resolve"));
    let closed = kernel.item(&id).expect("read").expect("item");
    assert!(!timed(&closed), "the answer takes the timer of the wait away");
    assert_eq!(set("later"), None);
    assert!(!kernel.item(&id).expect("read").expect("item").timers.contains_key("later"));
}

const HELD: &str = r#"
import { workflow, role } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "segura", steps: [approve({ sla: "24h", escalate: [role("diretor")] })] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn without_on_expire_the_lapsed_request_climbs_then_impedes_the_item_and_keeps_waiting() {
    let world = World::new();
    world.workflow("segura", HELD);
    let kernel = world.start().await;
    let id = kernel.create_item("segura", json!({})).expect("item");
    let at = notified_at(&until(&kernel, &id, |item| !item.deadlines.is_empty()).await);
    assert_eq!(kernel.tick_deadlines(at + 24 * HOUR).expect("tick"), 1);
    assert_eq!(kernel.tick_deadlines(at + 48 * HOUR).expect("tick"), 1);
    let held = kernel.item(&id).expect("read").expect("item");
    assert!(crate::texts::is_waiting_answer(held.impediment.as_ref().and_then(|found| found.reason.as_deref())));
    assert!(held.waiting_human(), "the request is still open");
    assert!(held.effects.values().all(|entry| entry.outcome.is_none() || entry.request.key.step != "approve"));
    assert_eq!(assigned(&held), Some(Assignee::Role("diretor".into())));
    let marks: Vec<serde_json::Value> = held
        .deadlines
        .values()
        .next()
        .expect("deadline")
        .history
        .iter()
        .map(|mark| json!(mark)["kind"].clone())
        .collect();
    assert_eq!(marks, ["notified", "escalated", "expired"]);
    assert_eq!(kernel.tick_deadlines(at + 96 * HOUR).expect("tick"), 0, "it lapses once");
    kernel.human_input(&id, "approve", "approve", json!({})).expect("answer");
    let done = ended(&kernel, &id).await;
    assert!(done.impediment.is_none(), "the answer lifts the impediment");
    assert!(done.steps.iter().any(|run| run.id == "approve" && run.state == StepState::Passed));
}
