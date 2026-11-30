use domain::effect::{Effect, EffectOutcome, IdempotencyKey};
use domain::workflow::WorkflowEvent;
use serde_json::json;

use super::restart::event;
use super::*;

const OLDER: &str = "2026-01-01T09:00:00Z";

const RACING: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "racing", async run(ctx) {
  const won = [];
  for (let round = 0; round < 2; round += 1) {
    const raced = await ctx.race([ctx.event("line.run.finished", { run: "r1" }), (branch) => branch.waitHuman([])]);
    won.push(raced.kind === "event" ? raced.value.id : raced.value.action);
  }
  return won;
} });
"#;

fn key_of(item: &WorkItem, wanted: fn(&Effect) -> bool) -> IdempotencyKey {
    let found = item.pending_effects().find(|request| wanted(&request.effect));
    found.map(|request| request.key.clone()).expect("the effect is pending")
}

fn answered(key: IdempotencyKey, value: Value) -> WorkflowEvent {
    WorkflowEvent::EffectResolved { key, outcome: EffectOutcome::Ok { value } }
}

async fn both(world: &World, source: &str, person_first: bool) -> (Handle, ItemId) {
    world.workflow("racing", source);
    let kernel = world.start().await;
    let id = kernel.create_item("racing", json!({ "title": "t" })).expect("item");
    let item = until(&kernel, &id, |item| item.pending_effects().count() == 2).await;
    crash(kernel).await;
    let heard = serde_json::to_value(event("e1", "fake.run.finished", json!({ "run": "r1", "updated": OLDER })));
    let heard = heard.expect("event");
    let mut resolved = vec![
        answered(key_of(&item, |effect| matches!(effect, Effect::WaitHuman { .. })), json!({ "action": "ok" })),
        answered(key_of(&item, |effect| matches!(effect, Effect::WaitEvent { .. })), heard),
    ];
    if !person_first {
        resolved.reverse();
    }
    world.store().append(&id, &resolved).expect("resolved");
    (world.start().await, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_that_loses_to_a_person_reaches_the_next_equal_wait() {
    let world = World::new();
    let (kernel, id) = both(&world, RACING, true).await;
    assert_eq!(output(&ended(&kernel, &id).await), json!(["ok", "e1"]));
}

const READING: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "racing", async run(ctx) {
  const raced = await ctx.race([ctx.event("line.run.finished", { run: "r1" }), (branch) => branch.waitHuman([])]);
  await ctx.call("line", "run", { run: "r1" });
  const next = await ctx.race([ctx.event("line.run.finished", { run: "r1" }), ctx.sleep(300)]);
  return [raced.value.action, next.kind];
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_event_that_lost_is_not_given_after_a_read_that_already_shows_more() {
    let world = super::anchored::world(json!([{
        "action": "line.run", "same": { "/data/run": "/result/ref" },
        "version": { "event": "/data/updated", "read": "/result/updated" },
    }]));
    world.provider.always("line.run", json!({ "ref": "r1", "updated": "2026-01-01T10:00:00Z" }));
    let (kernel, id) = both(&world, READING, true).await;
    assert_eq!(output(&ended(&kernel, &id).await), json!(["ok", "sleep"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_loses_to_an_event_answers_the_same_question_asked_again() {
    let world = World::new();
    let (kernel, id) = both(&world, RACING, false).await;
    assert_eq!(output(&ended(&kernel, &id).await), json!(["e1", "ok"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_loser_got_stays_decided_when_the_run_is_replayed() {
    let world = World::new();
    let held = RACING.replace("return won;", "await ctx.waitHuman([{ type: \"end\" }]); return won;");
    let (kernel, id) = both(&world, &held, true).await;
    let ending = |item: &WorkItem| item.pending_effects().count() == 1 && item.effects.len() == 5;
    until(&kernel, &id, ending).await;
    let log = world.store().events(&id, 0).expect("log");
    crash(kernel).await;
    let kernel = world.start().await;
    kernel.human_input(&id, "", "end", json!({})).expect("end");
    assert_eq!(output(&ended(&kernel, &id).await), json!(["ok", "e1"]));
    let replayed = world.store().events(&id, 0).expect("log");
    assert_eq!(replayed[..log.len()], log[..], "the log only grows");
}

fn taken_by_the_second_wait(event: &WorkflowEvent, first: &IdempotencyKey) -> bool {
    let WorkflowEvent::EffectResolved { key, outcome: EffectOutcome::Ok { value } } = event else { return false };
    value["id"] == "e1" && key != first
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_recorded_before_losers_were_kept_replays_as_it_was() {
    let world = World::new();
    let thrice = RACING.replace("round < 2", "round < 3");
    let (kernel, id) = both(&world, &thrice, true).await;
    until(&kernel, &id, |item| item.effects.len() == 6).await;
    crash(kernel).await;
    let log: Vec<WorkflowEvent> = world.store().events(&id, 0).expect("log").into_iter().map(|(_, e)| e).collect();
    let first = log.iter().find_map(|event| match event {
        WorkflowEvent::EffectResolved { key, outcome: EffectOutcome::Ok { value } } if value["id"] == "e1" => {
            Some(key.clone())
        }
        _ => None,
    });
    let first = first.expect("the first wait lost e1");
    let end = log.iter().position(|event| taken_by_the_second_wait(event, &first)).expect("the second wait took e1");
    let old = ItemId::from("recorded-before");
    let mut before: Vec<WorkflowEvent> = log[..=end].iter().map(|event| renamed(event, &id, &old)).collect();
    if let Some(WorkflowEvent::EffectResolved { outcome: EffectOutcome::Ok { value }, .. }) = before.last_mut() {
        value["id"] = json!("e2");
    }
    world.store().append(&old, &before).expect("an older run");
    let kernel = world.start().await;
    let item = ended(&kernel, &old).await;
    assert_eq!(output(&item), json!(["ok", "e2", "e1"]), "what was recorded stays and the loser waits its turn");
    assert!(item.impediment.is_none());
    let log = world.store().events(&old, 0).expect("log");
    assert!(log.iter().zip(&before).all(|((_, kept), recorded)| kept == recorded));
}

fn renamed(event: &WorkflowEvent, from: &ItemId, to: &ItemId) -> WorkflowEvent {
    let text = serde_json::to_string(event).expect("json").replace(from.as_str(), to.as_str());
    serde_json::from_str(&text).expect("event")
}
