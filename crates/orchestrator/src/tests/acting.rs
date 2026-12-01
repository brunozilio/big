use std::sync::atomic::Ordering;

use agent_engine::tools::{Workspace, hosted};
use domain::workflow::StepState;
use serde_json::json;

use super::*;

const FLOW: &str = r#"
import { workflow, step } from "sdk";
const plan = step({ name: "plan", async run(ctx) { return ctx.pass({ planned: true, why: ctx.from ? ctx.from.data : null }); } });
const work = step({ name: "work", async run(ctx, opts) {
  const done = await ctx.agent("worker", opts.prompt ?? "faça");
  return ctx.pass({ session: done.session });
} });
const ship = step({ name: "ship", async run(ctx) { return ctx.pass({ shipped: true }); } });
export default workflow({ name: "flow", ACTIONS steps: [plan(), work(), ship()] });
"#;

struct Held {
    world: World,
    kernel: Handle,
    id: ItemId,
}

impl Held {
    async fn new(actions: &str) -> Held {
        let world = World::new();
        world.engine.state.hold.store(true, Ordering::SeqCst);
        world.workflow("flow", &FLOW.replace("ACTIONS", actions));
        let kernel = world.start().await;
        let id = kernel.create_item("flow", json!({ "title": "t" })).expect("item");
        Held { world, kernel, id }
    }

    async fn runs(&self, wanted: usize) -> u64 {
        let found = eventually(|| {
            let requests = self.world.engine.requests();
            (requests.len() == wanted).then(|| requests[wanted - 1].host.credentials.client)
        });
        found.await.expect("the agent ran")
    }

    fn ask(&self, client: u64, input: &Value) -> Result<Value, String> {
        hosted::call(client, "SteerWorkflow", input, &Workspace::new("/work"))
    }

    fn release(&self) {
        self.world.engine.state.hold.store(false, Ordering::SeqCst);
    }

    async fn waiting(&self) -> WorkItem {
        until(&self.kernel, &self.id, WorkItem::waiting_human).await
    }

    fn answer(&self, action: &str) {
        self.kernel.human_input(&self.id, "work", action, json!({})).expect("answered");
    }
}

fn ran(item: &WorkItem) -> Vec<(&str, StepState)> {
    item.steps.iter().filter(|run| !run.id.is_empty()).map(|run| (run.id.as_str(), run.state)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_pauses_the_workflow_until_the_person_continues_it() {
    let held = Held::new("").await;
    let client = held.runs(1).await;
    let looked = held.ask(client, &json!({ "action": "look" })).expect("look").to_string();
    assert!(looked.contains("ship") && looked.contains("stepTypes"), "{looked}");
    held.ask(client, &json!({ "action": "pause", "reason": "falta a chave" })).expect("pause");
    held.release();
    let item = held.waiting().await;
    assert!(!ran(&item).iter().any(|(id, _)| *id == "ship"), "{:?}", ran(&item));
    let view = serde_json::to_string(&item.effects).expect("effects");
    assert!(view.contains("worker paused the workflow.** falta a chave"), "{view}");
    held.answer("workflow.continue");
    assert!(ended(&held.kernel, &held.id).await.is_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_is_taken_back_in_the_step_and_resumed_from_the_conversation() {
    let held = Held::new("").await;
    let client = held.runs(1).await;
    held.ask(client, &json!({ "action": "pause" })).expect("pause");
    held.ask(client, &json!({ "action": "resume" })).expect("resume");
    held.ask(client, &json!({ "action": "pause", "reason": "de novo" })).expect("pause");
    held.release();
    held.waiting().await;
    let talking = agent_engine::tools::clients::fresh();
    held.kernel.offer_steering(talking, "s1", "worker");
    let refused = held.ask(talking, &json!({ "action": "back", "step": "plan" })).expect_err("only in a step");
    assert!(refused.contains("Only the agent working on a step"), "{refused}");
    held.ask(talking, &json!({ "action": "resume" })).expect("resumed");
    assert!(ended(&held.kernel, &held.id).await.is_finished());
    agent_engine::tools::clients::release(talking);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_taken_back_stops_nothing() {
    let held = Held::new("").await;
    let client = held.runs(1).await;
    held.ask(client, &json!({ "action": "pause" })).expect("pause");
    held.ask(client, &json!({ "action": "resume" })).expect("resume");
    held.release();
    assert!(ended(&held.kernel, &held.id).await.is_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_sends_the_workflow_back_and_the_step_hears_why() {
    let held = Held::new("").await;
    let client = held.runs(1).await;
    let unknown = held.ask(client, &json!({ "action": "back", "step": "ship" })).expect_err("did not run");
    assert!(unknown.contains("no earlier step ship"), "{unknown}");
    held.ask(client, &json!({ "action": "back", "step": "plan", "reason": "o contrato mudou" })).expect("back");
    held.release();
    let item = ended(&held.kernel, &held.id).await;
    let plan = item.step("plan", Some("main")).expect("plan");
    assert_eq!(plan.output["why"]["reason"], "o contrato mudou");
    assert!(plan.attempt > 1 && item.is_finished(), "{plan:?}");
    assert_eq!(held.world.engine.requests().len(), 2, "the step ran again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_is_added_only_when_the_person_approves_and_survives_a_restart() {
    let held = Held::new("").await;
    let client = held.runs(1).await;
    let add = json!({ "action": "add", "id": "check", "step": "work", "options": { "prompt": "confira" }, "reason": "falta revisar" });
    held.ask(client, &add).expect("asked");
    for (input, why) in [
        (json!({ "action": "add", "id": "plan", "step": "work" }), "already a step"),
        (json!({ "action": "add", "id": "x/y", "step": "work" }), "letters, digits"),
        (json!({ "action": "add", "id": "z", "step": "nothing" }), "no step type"),
    ] {
        let refused = held.ask(client, &input).expect_err("refused");
        assert!(refused.contains(why), "{refused}");
    }
    held.release();
    held.waiting().await;
    let Held { world, kernel, id } = held;
    crash(kernel).await;
    let kernel = world.start().await;
    kernel.human_input(&id, "work", "add", json!({})).expect("approved");
    let item = ended(&kernel, &id).await;
    let order: Vec<&str> = ran(&item).into_iter().map(|(id, _)| id).collect();
    assert_eq!(order, ["plan", "work", "check", "ship"]);
    assert!(world.engine.requests().iter().any(|request| request.prompt.text.contains("confira")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declined_step_never_runs_and_a_workflow_says_what_agents_may_do() {
    let held = Held::new(r#"actions: { pause: false, back: [], add: ["work"] },"#).await;
    let client = held.runs(1).await;
    let refused = |input: Value| held.ask(client, &input).expect_err("refused");
    assert!(refused(json!({ "action": "pause" })).contains("does not let agents pause"));
    assert!(refused(json!({ "action": "back", "step": "plan" })).contains("does not let agents send it back"));
    assert!(refused(json!({ "action": "add", "id": "x", "step": "ship" })).contains("does not let agents add ship"));
    held.ask(client, &json!({ "action": "add", "id": "check", "step": "work" })).expect("allowed");
    held.release();
    held.waiting().await;
    held.answer("decline");
    let item = ended(&held.kernel, &held.id).await;
    assert!(item.step("check", Some("main")).is_none() && item.is_finished());
}
