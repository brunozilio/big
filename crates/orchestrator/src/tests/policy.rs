use domain::permission::{Allowed, Behavior, Grant, Manual, Rule, allowed};
use serde_json::json;

use super::*;

const LINKING: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "linking",
  async run(ctx) {
    try {
      const done = await ctx.call("desk", "link_issues", { issue: "K-1", to: "K-2" });
      return { linked: done.n };
    } catch (error) {
      return { kind: error.kind, message: error.message };
    }
  },
});
"#;

const MERGING: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "merging",
  async run(ctx) {
    const merged = await ctx.call("code", "merge", { bid: 7, method: "squash" });
    return { merged: merged.merged };
  },
});
"#;

pub(super) fn tool(action: &str) -> String {
    domain::mcp::served_name(&domain::mcp::connectors_server(), &domain::mcp::connector_tool("Fake", action))
}

pub(super) fn listing(rules: Vec<Rule>) -> Arc<Manual> {
    let mut list = Allowed::of(agent_engine::policy_gate::starting().grants());
    for rule in rules {
        list.add(rule);
    }
    let clock = Arc::new(Manual::at(START));
    allowed::install(list, Arc::new(|_: &Allowed| {}), clock.clone());
    clock
}

const START: u64 = 1_800_000_000_000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

async fn linked(world: &World) -> (Handle, ItemId) {
    world.workflow("linking", LINKING);
    let kernel = world.start().await;
    let id = kernel.create_item("linking", json!({})).expect("item");
    (kernel, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_in_the_list_stops_a_workflow_call_before_it_reaches_the_connector() {
    listing(vec![Rule::new(Grant::Tool(tool("desk.link_issues")), Behavior::Deny)]);
    let world = World::new();
    let (kernel, id) = linked(&world).await;
    let answer = output(&ended(&kernel, &id).await);
    assert_eq!(answer["kind"], "permanent", "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("blocked_by_policy") && message.contains("denied by the permission list"), "{answer}");
    assert_eq!(world.provider.count("desk.link_issues"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ask_rule_puts_a_permission_on_the_item_and_the_call_runs_once_a_person_allows_it() {
    listing(vec![Rule::new(Grant::Tool(tool("desk.link_issues")), Behavior::Ask)]);
    let world = World::new();
    let (kernel, id) = linked(&world).await;
    let asked = first_ask(&kernel).await;
    assert_eq!(asked.item, id);
    let AskKind::Permission { tool: named, subject, rememberable, .. } = &asked.ask.kind else {
        panic!("a policy ask is a permission: {asked:?}");
    };
    assert_eq!(
        (named.as_str(), subject.as_str(), *rememberable),
        (tool("desk.link_issues").as_str(), "desk.link_issues", false)
    );
    assert_eq!(world.provider.count("desk.link_issues"), 0, "nothing runs before the answer");
    kernel.answer_ask(&asked.ask.id, &Decision::Allow).expect("answer");
    assert_eq!(output(&ended(&kernel, &id).await), json!({ "linked": 1 }));
    assert!(kernel.asks().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_refuses_the_ask_blocks_the_call() {
    listing(vec![Rule::new(Grant::Tool(tool("desk.link_issues")), Behavior::Ask)]);
    let world = World::new();
    let (kernel, id) = linked(&world).await;
    let asked = first_ask(&kernel).await;
    kernel.answer_ask(&asked.ask.id, &Decision::Deny).expect("answer");
    let answer = output(&ended(&kernel, &id).await);
    let message = answer["message"].as_str().unwrap_or_default();
    assert_eq!(message, format!("declined: {} was refused by the person asked.", tool("desk.link_issues")));
    assert_eq!(world.provider.count("desk.link_issues"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_autonomous_merge_runs_under_the_shipped_list_and_a_rule_that_allows_it_still_allows_it() {
    for rules in [Vec::new(), vec![Rule::new(Grant::Tool(tool("code.merge")), Behavior::Allow)]] {
        listing(rules);
        let world = World::new();
        world.provider.always("code.merge", json!({ "merged": true, "sha": "abc" }));
        world.workflow("merging", MERGING);
        let kernel = world.start().await;
        let id = kernel.create_item("merging", json!({})).expect("item");
        assert_eq!(output(&ended(&kernel, &id).await), json!({ "merged": true }));
        assert_eq!(world.provider.count("code.merge"), 1);
        assert!(kernel.asks().is_empty(), "the merge never asks");
    }
}

const HIDING: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "hiding",
  async run(ctx) {
    try {
      await ctx.call("desk", "comment", { issue: "K-1", text: "ok\u202Eexe" });
      return "sent";
    } catch (error) {
      return { kind: error.kind, message: error.message };
    }
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_the_item_ends_the_wait_for_a_person() {
    listing(vec![Rule::new(Grant::Tool(tool("desk.link_issues")), Behavior::Ask)]);
    let world = World::new();
    let (kernel, id) = linked(&world).await;
    first_ask(&kernel).await;
    kernel.cancel(&id).expect("cancel");
    let item = ended(&kernel, &id).await;
    assert!(matches!(item.ending, Some(domain::workflow::Ending::Cancelled { .. })), "{:?}", item.ending);
    let cleared = eventually(|| kernel.asks().is_empty().then_some(())).await;
    assert!(cleared.is_some(), "the ask leaves with the item");
    assert_eq!(world.provider.count("desk.link_issues"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_has_no_one_to_ask_so_an_ask_rule_refuses() {
    listing(vec![Rule::new(Grant::Tool(tool("desk.link_issues")), Behavior::Ask)]);
    let world = World::new();
    world.workflow("linking", LINKING);
    let kernel = world.start().await;
    let input = json!({ "schedule": { "subject": "schedule:linking:-:x" } });
    let id = kernel.create_item("linking", input).expect("item");
    let answer = output(&ended(&kernel, &id).await);
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.starts_with("unavailable: ") && message.contains("asks a person first"), "{answer}");
    assert!(kernel.asks().is_empty());
    assert_eq!(world.provider.count("desk.link_issues"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_safety_floor_bars_a_workflow_call_no_one_can_approve() {
    listing(Vec::new());
    let world = World::new();
    world.workflow("hiding", HIDING);
    let kernel = world.start().await;
    let id = kernel.create_item("hiding", json!({})).expect("item");
    let answer = output(&ended(&kernel, &id).await);
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("blocked_by_policy") && message.contains("safety floor"), "{answer}");
    assert!(kernel.asks().is_empty());
    assert_eq!(world.provider.count("desk.comment"), 0);
}

const CLOSING: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "closing",
  async run(ctx) {
    try {
      const done = await ctx.call("desk", "close", { issue: "K-1" });
      return { closed: done.closed };
    } catch (error) {
      return { kind: error.kind, message: error.message };
    }
  },
});
"#;

async fn closed(kernel: &Handle) -> serde_json::Value {
    let id = kernel.create_item("closing", json!({})).expect("item");
    output(&ended(kernel, &id).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_call_runs_only_while_its_grant_holds_and_stops_once_it_runs_out_or_is_revoked() {
    let grant =
        Rule { expires_at: Some(START + DAY_MS), ..Rule::new(Grant::Tool(tool("desk.close")), Behavior::Allow) };
    let clock = listing(vec![grant.clone()]);
    let world = World::new();
    world.provider.always("desk.close", json!({ "closed": true }));
    world.workflow("closing", CLOSING);
    let kernel = world.start().await;
    assert_eq!(closed(&kernel).await, json!({ "closed": true }));
    clock.set(START + DAY_MS);
    let expired = closed(&kernel).await;
    assert!(expired["message"].as_str().is_some_and(|told| told.contains("declared not to run")), "{expired}");
    clock.set(START);
    assert_eq!(closed(&kernel).await, json!({ "closed": true }));
    allowed::change(|list| {
        list.revoke(&grant);
    });
    let revoked = closed(&kernel).await;
    assert!(revoked["message"].as_str().is_some_and(|told| told.contains("blocked_by_policy")), "{revoked}");
    assert_eq!(world.provider.count("desk.close"), 2);
}
