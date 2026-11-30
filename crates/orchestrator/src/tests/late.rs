use domain::effect::{Effect, EffectOutcome};
use domain::workflow::WorkflowEvent;
use serde_json::json;
use sync::Announced;

use super::restart::event;
use super::*;
use crate::answers::Answer;
use crate::error::Error;

fn asking(second: &str) -> String {
    format!(
        r#"import {{ workflow }} from "sdk";
const asks = (ctx, view) => ctx.race([ctx.event("line.run.finished", {{ run: "r1" }}), (branch) => branch.waitHuman([{{ type: view }}]), ctx.sleep(4000)]);
export default workflow({{ name: "late", async run(ctx) {{
  const first = await asks(ctx, "deploy");
  await ctx.event("line.run.finished", {{ run: "r2" }});
  const again = await asks(ctx, "{second}");
  return [first.kind, (again.value && again.value.action) || again.kind];
}} }});
"#
    )
}

fn questions(item: &WorkItem) -> Vec<(String, Option<EffectOutcome>)> {
    let mut found: Vec<_> =
        item.effects.values().filter(|entry| matches!(entry.request.effect, Effect::WaitHuman { .. })).collect();
    found.sort_by_key(|entry| entry.request.key.seq);
    found.into_iter().map(|entry| (entry.request.key.to_string(), entry.outcome.clone())).collect()
}

async fn cancelled(world: &World, second: &str) -> (Handle, ItemId, String) {
    world.workflow("late", &asking(second));
    let kernel = world.start().await;
    let id = kernel.create_item("late", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, |item| item.pending_effects().count() == 3).await;
    delivered(&kernel, "e1", "r1").await;
    let gone = |item: &WorkItem| questions(item).iter().any(|(_, outcome)| outcome == &Some(EffectOutcome::Cancelled));
    let item = until(&kernel, &id, |item| gone(item) && item.pending_effects().count() == 1).await;
    let asked = questions(&item)[0].0.clone();
    (kernel, id, asked)
}

async fn delivered(kernel: &Handle, id: &str, run: &str) {
    let found = event(id, "line.run.finished", json!({ "run": run }));
    let woke = eventually(|| (kernel.deliver_event(&found).expect("deliver") == 1).then_some(())).await;
    assert!(woke.is_some(), "{id} reached its wait");
}

fn answered(kernel: &Handle, id: &ItemId, asked: &str, action: &str) -> crate::error::Result<()> {
    kernel.answer(id, &Answer { step: "", asked: Some(asked), action, payload: &json!({}), by: "Ana" })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_after_its_wait_was_cancelled_reaches_the_same_question_asked_again() {
    let world = World::new();
    let (kernel, id, asked) = cancelled(&world, "deploy").await;
    let late = answered(&kernel, &id, &asked, "yes");
    assert!(matches!(late, Err(Error::Late { kept: true, .. })), "{late:?}");
    let second = answered(&kernel, &id, &asked, "no");
    assert!(matches!(second, Err(Error::Late { kept: false, .. })), "the first answer stays: {second:?}");
    delivered(&kernel, "e2", "r2").await;
    assert_eq!(output(&ended(&kernel, &id).await), json!(["event", "yes"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_answer_survives_a_restart_and_the_log_only_grows() {
    let world = World::new();
    let (kernel, id, asked) = cancelled(&world, "deploy").await;
    assert!(answered(&kernel, &id, &asked, "yes").is_err());
    let log = world.store().events(&id, 0).expect("log");
    crash(kernel).await;
    let kernel = world.start().await;
    delivered(&kernel, "e2", "r2").await;
    assert_eq!(output(&ended(&kernel, &id).await), json!(["event", "yes"]));
    let replayed = world.store().events(&id, 0).expect("log");
    assert_eq!(replayed[..log.len()], log[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_answer_is_not_given_to_another_question() {
    let world = World::new();
    let (kernel, id, asked) = cancelled(&world, "rollback").await;
    assert!(answered(&kernel, &id, &asked, "yes").is_err());
    delivered(&kernel, "e2", "r2").await;
    let item = until(&kernel, &id, |item| item.pending_effects().count() == 3).await;
    let open = questions(&item).into_iter().find(|(_, outcome)| outcome.is_none()).expect("the other question waits").0;
    let stale = answered(&kernel, &id, &asked, "yes");
    assert!(matches!(stale, Err(Error::Late { kept: false, .. })), "{stale:?}");
    let item = kernel.item(&id).expect("item").expect("there");
    assert!(questions(&item).iter().any(|(key, outcome)| key == &open && outcome.is_none()), "it still waits");
    answered(&kernel, &id, &open, "no").expect("the open one is answered");
    assert_eq!(output(&ended(&kernel, &id).await), json!(["event", "no"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_the_old_wait_answers_the_same_question_already_asked_again() {
    let world = World::new();
    let (kernel, id, asked) = cancelled(&world, "deploy").await;
    delivered(&kernel, "e2", "r2").await;
    until(&kernel, &id, |item| item.pending_effects().count() == 3).await;
    answered(&kernel, &id, &asked, "yes").expect("the same question is open");
    assert_eq!(output(&ended(&kernel, &id).await), json!(["event", "yes"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_recorded_before_answers_were_kept_goes_on_waiting_for_its_question() {
    let world = World::new();
    let (kernel, id, _) = cancelled(&world, "deploy").await;
    delivered(&kernel, "e2", "r2").await;
    until(&kernel, &id, |item| item.pending_effects().count() == 3).await;
    let log = world.store().events(&id, 0).expect("log");
    crash(kernel).await;
    let kernel = world.start().await;
    let item = until(&kernel, &id, |item| item.pending_effects().count() == 3).await;
    assert_eq!(questions(&item).iter().filter(|(_, outcome)| outcome.is_none()).count(), 1);
    let replayed = world.store().events(&id, 0).expect("log");
    assert_eq!(replayed[..log.len()], log[..]);
    kernel.human_input(&id, "", "yes", json!({})).expect("answered");
    assert_eq!(output(&ended(&kernel, &id).await), json!(["event", "yes"]));
}

const STEPPED: &str = r#"import { workflow, step, role } from "sdk";
const first = step({ name: "first", async run(ctx) {
  await ctx.race([ctx.event("line.run.finished", { run: "r1" }), (branch) => branch.waitHuman([{ type: "deploy" }], { assignTo: role("author") })]);
  return ctx.pass({});
} });
const second = step({ name: "second", async run(ctx) {
  const answer = await ctx.waitHuman([{ type: "rollback" }]);
  return ctx.pass({ action: answer.action });
} });
export default workflow({ name: "stepped", steps: [first({ id: "first" }), second({ id: "second", needs: ["first"] })] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_a_cancelled_question_never_goes_to_the_question_of_another_step() {
    let world = World::new();
    world.workflow("stepped", STEPPED);
    let kernel = world.start().await;
    let id = kernel.create_item("stepped", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, |item| item.pending_effects().count() == 2).await;
    delivered(&kernel, "e1", "r1").await;
    until(&kernel, &id, |item| questions(item).len() == 2).await;
    let late = kernel.human_input(&id, "first", "yes", json!({}));
    assert!(matches!(late, Err(Error::Late { .. })), "{late:?}");
    let item = kernel.item(&id).expect("item").expect("there");
    assert!(questions(&item).iter().any(|(_, outcome)| outcome.is_none()), "the other step still waits");
    let author = Some(domain::workflow::Assignee::Role("author".into()));
    assert_eq!(kernel.assigned(&id, "first", None).expect("item"), author, "who may answer it late is who was asked");
    let asked = questions(&item)[0].0.clone();
    assert_eq!(kernel.assigned(&id, "second", Some(&asked)).expect("item"), author);
}

const WAITING: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "announced", async run(ctx) {
  const heard = await ctx.event("desk.status.changed", { subject: "K-1" });
  return heard.id;
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_announcement_resolves_its_wait_only_if_the_item_is_still_at_the_version_it_was_compared_at() {
    let world = World::new();
    world.workflow("announced", WAITING);
    let kernel = world.start().await;
    let id = kernel.create_item("announced", json!({ "title": "t" })).expect("item");
    let waits = || kernel.shared.waits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len();
    eventually(|| (waits() == 1).then_some(())).await.expect("it waits");
    let mut found = event("e1", "desk.status.changed", json!({}));
    found.subject = "K-1".into();
    let stale = kernel.item(&id).expect("item").expect("there").version;
    kernel.record(&id, &[WorkflowEvent::StatusSet("Review".into())]).expect("moved");
    let told = [WorkflowEvent::Reconciled {
        field: "status".into(),
        local: json!("a"),
        remote: json!("b"),
        action: "event".into(),
    }];
    let overtaken = kernel.announce_at(&found, &id, stale, &told).expect("announced");
    assert_eq!((overtaken, waits()), (Announced::Overtaken, 1), "the wait is still there");
    let fresh = kernel.item(&id).expect("item").expect("there");
    assert_eq!(fresh.pending_effects().count(), 1);
    assert_eq!(kernel.announce_at(&found, &id, fresh.version, &told).expect("announced"), Announced::Heard);
    assert_eq!(output(&ended(&kernel, &id).await), json!("e1"));
    let log = world.store().events(&id, 0).expect("log");
    let at = log.iter().position(|(_, event)| event == &told[0]).expect("told");
    assert!(matches!(log[at + 1].1, WorkflowEvent::EffectResolved { .. }), "told and resolved in one write");
    let unheard = event("e9", "desk.other", json!({}));
    let version = kernel.item(&id).expect("item").expect("there").version;
    assert_eq!(kernel.announce_at(&unheard, &id, version, &told).expect("announced"), Announced::Unheard);
}
