#![allow(clippy::expect_used, clippy::panic, reason = "a failed step stops the test")]

mod e2e;

use domain::workflow::{ItemId, WorkflowEvent};
use e2e::{Hub, Server, step, waiting_on};
use serde_json::{Value, json};

fn new_item(text: &str) -> Value {
    json!({ "text": text, "issue": null, "model": "auto", "attachments": [] })
}

fn reconciled(server: &Server, id: &str) -> Vec<(String, String)> {
    let events = server.store.timed_events(&ItemId::from(id), 0).expect("events");
    events
        .into_iter()
        .filter_map(|(_, _, event)| match event {
            WorkflowEvent::Reconciled { field, action, .. } => Some((field, action)),
            _ => None,
        })
        .collect()
}

fn observed(server: &Server, id: &str) -> Vec<String> {
    let events = server.store.timed_events(&ItemId::from(id), 0).expect("events");
    events
        .into_iter()
        .flat_map(|(_, _, event)| match event {
            WorkflowEvent::ExternalObserved(seen) => seen.names().into_iter().map(str::to_owned).collect(),
            _ => Vec::new(),
        })
        .collect()
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    assert!(e2e::eventually(|| check().then_some(())).await.is_some(), "{what} never happened");
}

async fn to_review(server: &Server, text: &str) -> String {
    let id = server.create(new_item(text)).await;
    server.approve_plan(&id).await;
    server.until(&id, "the review waits", |item| waiting_on(item, "review")).await;
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn an_issue_moved_outside_is_put_back_and_a_deploy_approved_outside_lets_the_item_finish() {
    let hub = Hub::delivering();
    let server = hub.start().await;
    let id = to_review(&server, "Mudanças por fora").await;
    assert_eq!(hub.tracker.statuses_of("K-101"), ["Fazendo"]);
    hub.tracker.move_outside("K-101", "A fazer");
    eventually("the status is put back", || hub.tracker.statuses_of("K-101").len() == 2).await;
    assert_eq!(hub.tracker.statuses_of("K-101"), ["Fazendo", "Fazendo"]);
    assert_eq!(hub.tracker.state().issues["K-101"].status, "Fazendo");
    assert!(
        reconciled(&server, &id).contains(&("status".into(), "reapplied".into())),
        "{:?}",
        reconciled(&server, &id)
    );

    server.input(&id, "review", "review", json!({ "verdict": "approve", "body": "", "notes": [] })).await;
    server.until(&id, "the merge waits", |item| waiting_on(item, "merge")).await;
    server.input(&id, "merge", "merge", json!({ "method": "squash" })).await;
    server.until(&id, "the deploy waits", |item| waiting_on(item, "release")).await;
    hub.forge.approve_deploy();
    let done = server.until(&id, "the delivery", |item| item["group"] == "delivered").await;
    assert_eq!(done["status"], "Feito");
    assert!(hub.forge.state().deploy_reviews.is_empty(), "nobody approved through the API");
    assert_eq!(hub.tracker.state().created, 1);
    assert_eq!(hub.forge.pulls_created(), 1);
    assert_eq!(hub.forge.state().merges, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_request_closed_outside_reaches_the_item_by_event_and_the_merge_stops_with_you() {
    let hub = Hub::delivering();
    let server = hub.start().await;
    let id = to_review(&server, "PR fechado").await;
    hub.forge.close_pull("acme/app#1");
    e2e::eventually(|| observed(&server, &id).iter().any(|kind| kind == "code.pr.closed").then_some(())).await;
    assert!(observed(&server, &id).iter().any(|kind| kind == "code.pr.closed"), "{:?}", observed(&server, &id));
    server.input(&id, "review", "review", json!({ "verdict": "approve", "body": "", "notes": [] })).await;
    server.until(&id, "the merge waits", |item| waiting_on(item, "merge")).await;
    server.input(&id, "merge", "merge", json!({ "method": "squash" })).await;
    let stuck = server.until(&id, "the merge stops", |item| item["impediment"].is_object()).await;
    assert_eq!(stuck["group"], "you");
    assert!(stuck["impediment"]["reason"].as_str().is_some_and(|reason| reason.starts_with("Merge failed")), "{stuck}");
    assert!(
        ["failed", "waiting_human"].contains(&step(&stuck, "merge")["state"].as_str().unwrap_or_default()),
        "{stuck}"
    );
    assert_eq!(hub.forge.state().merges, 0);
    assert_eq!(hub.forge.pulls_created(), 1);
    assert_eq!(hub.tracker.state().created, 1);
}

const LEAN: &str = r#"
import { workflow, step, chat, markdown, actions } from "sdk";

const pullRequest = { schema_version: 1, kind: "pr", url: "url", done: { merged: true }, source: "pull_request", via: "code" };

const plan = step({ name: "plan", async run(ctx) {
  const done = await ctx.agent("planner", `Planeje: ${ctx.item.title}`, { mode: "plan" });
  return ctx.pass({ session: done.session });
} });
const ticket = step({ name: "ticket", provides: "issue", async run(ctx) {
  const made = await ctx.call("tracker", "create_issue", { project: "K", title: ctx.item.title });
  return ctx.pass({ issue: made.ref });
} });
const develop = step({ name: "develop", async run(ctx) {
  const done = await ctx.agent("developer", "Implemente", { worktree: ctx.item.branch ?? ctx.item.id });
  return ctx.pass({ session: done.session });
} });
const pr = step({ name: "pr", delivers: pullRequest, async run(ctx) {
  const made = await ctx.call("code", "open_pull_request", { head: ctx.item.branch, title: ctx.item.title });
  return ctx.pass({ pr: made.ref, url: made.url });
} });
const merge = step({ name: "merge", async run(ctx) {
  await ctx.waitHuman([markdown("Integrar?"), actions(["merge"])]);
  const opened = ctx.output("pr");
  const done = await ctx.call("code", "merge", { pr: opened.pr });
  return ctx.pass({ pr: opened.pr, url: opened.url, merged: done.merged });
} });

export default workflow({
  name: "enxuto",
  statuses: ["Etapa 1", "Etapa 2", "Etapa 3"],
  steps: [plan({ status: "Etapa 1" }), ticket(), develop({ status: "Etapa 2" }), pr(), merge({ doneStatus: "Etapa 3" })],
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_new_workflow_in_the_repository_changes_the_steps_and_the_statuses_sent_to_the_tracker() {
    let hub = Hub::new();
    let server = hub.start().await;
    let old = to_review(&server, "Antes da troca").await;
    server.stop().await;

    hub.write("workflows/default.ts", LEAN);
    let server = hub.start().await;
    let kept = server.until(&old, "the old item keeps its own workflow", |item| waiting_on(item, "review")).await;
    assert!(kept["impediment"].is_null(), "{kept}");
    assert!(kept["steps"].as_array().is_some_and(|steps| steps.iter().any(|step| step["id"] == "ci")), "{kept}");
    let id = server.create(new_item("Depois da troca")).await;
    let created = server.item(&id).await;
    let ids: Vec<&str> =
        created["steps"].as_array().expect("steps").iter().filter_map(|step| step["id"].as_str()).collect();
    assert_eq!(ids, ["plan", "ticket", "develop", "pr", "merge"]);
    server.approve_plan(&id).await;
    let merging = server.until(&id, "the merge waits", |item| waiting_on(item, "merge")).await;
    assert_eq!(merging["status"], "Etapa 2");
    server.input(&id, "merge", "merge", json!({})).await;
    let done = server.until(&id, "the delivery", |item| item["group"] == "delivered").await;
    assert_eq!(done["status"], "Etapa 3");
    assert_eq!((done["delivered"]["kind"].clone(), done["delivered"]["done"].clone()), (json!("pr"), json!(true)));
    let sent = hub.tracker.statuses_of("K-102");
    assert!(sent.ends_with(&["Etapa 2".to_owned(), "Etapa 3".to_owned()]), "{sent:?}");
    assert!(sent.iter().all(|status| status.starts_with("Etapa")), "{sent:?}");
    assert_eq!(hub.forge.state().merges, 1);
}
