use serde_json::json;
use store::Application;

use super::*;

const STORY: &str = r#"import { workflow, step } from "sdk";
const merge = step({ name: "merge", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({ sha: "abc" }); } });
export default workflow({ name: "story", steps: [merge({})] });
"#;

const BUNDLE: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "bundle",
  triggers: [on("item.step.finished", { data: { step: "merge", state: "passed" } }, { route: "accepting", title: "Bundle" })],
  async run(ctx) {
    let open = true;
    for (;;) {
      if (open) for (const id of await ctx.unclaimed("merge")) await ctx.link(id);
      const answer = await ctx.race([
        ctx.event("item.step.finished", { data: { step: "merge", state: "passed" } }),
        (branch) => branch.waitHuman([]),
      ]);
      if (answer.kind === "event") continue;
      const said = answer.value;
      if (said.action === "release") await ctx.unlink(said.values.item);
      if (said.action === "seal") { open = false; await ctx.accept(false); }
      if (said.action === "done") return { links: (await ctx.items([])).length };
    }
  },
});
"#;

fn world() -> World {
    let world = World::new();
    world
        .store()
        .save_application(&Application { id: "app".into(), name: "Checkout".into(), ..Application::default() })
        .expect("app");
    world.workflow("story", STORY);
    world.workflow("bundle", BUNDLE);
    world
}

async fn merged(kernel: &Handle) -> ItemId {
    let story =
        kernel.create_item("story", json!({ "title": "Story", "application": { "id": "app" } })).expect("story");
    until(kernel, &story, WorkItem::waiting_human).await;
    kernel.human_input(&story, "merge", "ok", json!({})).expect("merge");
    until(kernel, &story, |item| item.is_finished()).await;
    story
}

fn bundles_now(kernel: &Handle) -> Vec<WorkItem> {
    kernel
        .items()
        .expect("items")
        .into_iter()
        .filter(|item| item.workflow == "bundle")
        .map(|summary| kernel.item(&summary.id).expect("store").expect("item"))
        .collect()
}

async fn bundles(kernel: &Handle, count: usize) -> Vec<WorkItem> {
    let found = eventually(|| Some(bundles_now(kernel)).filter(|found| found.len() >= count)).await;
    found.unwrap_or_else(|| panic!("there were never {count} bundles: {:?}", bundles_now(kernel)))
}

#[tokio::test(flavor = "multi_thread")]
async fn merged_stories_gather_in_the_open_bundle_until_it_is_sealed_and_then_a_new_one_opens() {
    let world = world();
    let kernel = world.start().await;
    let first = merged(&kernel).await;
    let opened = bundles(&kernel, 1).await;
    assert_eq!(opened.len(), 1);
    let bundle = opened[0].id.clone();
    let kept = until(&kernel, &bundle, |item| item.links == vec![first.clone()]).await;
    assert!(kept.accepting);
    assert_eq!(kept.input["title"], "Bundle");
    let second = merged(&kernel).await;
    until(&kernel, &bundle, |item| item.links.contains(&second)).await;
    assert_eq!(bundles_now(&kernel).len(), 1);
    until(&kernel, &bundle, WorkItem::waiting_human).await;
    kernel.human_input(&bundle, "", "release", json!({ "item": second.to_string() })).expect("release");
    let released = until(&kernel, &bundle, |item| item.released == vec![second.clone()]).await;
    assert_eq!(released.links, vec![first.clone()]);
    until(&kernel, &bundle, WorkItem::waiting_human).await;
    kernel.human_input(&bundle, "", "seal", json!({})).expect("seal");
    until(&kernel, &bundle, |item| !item.accepting).await;
    let third = merged(&kernel).await;
    let all = bundles(&kernel, 2).await;
    assert_eq!(all.len(), 2);
    let fresh = all.into_iter().find(|item| item.id != bundle).expect("a new bundle");
    let fresh = until(&kernel, &fresh.id, |item| item.links == vec![third.clone()]).await;
    assert!(fresh.accepting);
    let old = kernel.item(&bundle).expect("store").expect("item");
    assert!(!old.links.contains(&third));
}

const CHOOSY: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "bundle",
  groups: { link: "join", unlink: "leave", admits: (member) => member.input.lane === "kept" && member.steps.some((run) => run.id === "merge") },
  triggers: [on("item.step.finished", { data: { step: "merge", state: "passed" } }, { route: "accepting", title: "Bundle" })],
  async run(ctx) {
    for (;;) {
      for (const id of await ctx.unclaimed("merge")) await ctx.link(id);
      const answer = await ctx.race([
        ctx.event("item.step.finished", { data: { step: "merge", state: "passed" } }),
        (branch) => branch.waitHuman([]),
      ]);
      if (answer.kind !== "event" && answer.value.action === "done") return null;
    }
  },
});
"#;

async fn merged_in(kernel: &Handle, lane: &str) -> ItemId {
    let input = json!({ "title": "Story", "application": { "id": "app" }, "lane": lane });
    let story = kernel.create_item("story", input).expect("story");
    until(kernel, &story, WorkItem::waiting_human).await;
    kernel.human_input(&story, "merge", "ok", json!({})).expect("merge");
    until(kernel, &story, |item| item.is_finished()).await;
    story
}

#[tokio::test(flavor = "multi_thread")]
async fn the_grouping_workflow_says_which_items_join_it_and_the_others_open_nothing() {
    let world = world();
    world.workflow("bundle", CHOOSY);
    let kernel = world.start().await;
    let left = merged_in(&kernel, "left").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(bundles_now(&kernel).is_empty(), "an item the workflow does not admit opens no group");
    let kept = merged_in(&kernel, "kept").await;
    let bundle = bundles(&kernel, 1).await.remove(0).id;
    let item = until(&kernel, &bundle, |item| item.links == vec![kept.clone()] && item.waiting_human()).await;
    assert!(!item.links.contains(&left));
    let described = kernel.grouping_workflow(&Value::Null);
    assert_eq!(described.as_deref(), Some("bundle"));
}

const LINKING: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "bundle",
  triggers: [on("item.step.finished", { data: { step: "merge", state: "passed" } }, { route: "accepting", title: "Bundle" })],
  async run(ctx) {
    for (;;) {
      const found = await ctx.unclaimed("merge");
      await ctx.waitHuman([]);
      for (const id of found) await ctx.link(id);
      await ctx.event("item.step.finished", { data: { step: "merge", state: "passed" } });
    }
  },
});
"#;

const GATED: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "bundle",
  triggers: [on("item.step.finished", { data: { step: "merge", state: "passed" } }, { route: "accepting", title: "Bundle" })],
  async run(ctx) {
    for (;;) {
      for (const id of await ctx.unclaimed("merge")) await ctx.link(id);
      const said = await ctx.waitHuman([]);
      if (said.action === "done") return null;
      await ctx.event("item.step.finished", { data: { step: "merge", state: "passed" } });
    }
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_finishes_after_the_group_read_its_members_and_before_it_waits_still_reaches_the_wait() {
    let world = world();
    world.workflow("bundle", GATED);
    let kernel = world.start().await;
    let first = merged(&kernel).await;
    let bundle = bundles(&kernel, 1).await.remove(0).id;
    until(&kernel, &bundle, |item| item.links == vec![first.clone()] && item.waiting_human()).await;
    let second = merged(&kernel).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!kernel.item(&bundle).expect("store").expect("item").links.contains(&second));
    kernel.human_input(&bundle, "", "next", json!({})).expect("next");
    let item = until(&kernel, &bundle, |item| item.links.contains(&second)).await;
    assert_eq!(item.links, vec![first, second]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_finishes_before_the_group_links_what_it_read_still_reaches_the_wait_once() {
    let world = world();
    world.workflow("bundle", LINKING);
    let kernel = world.start().await;
    let first = merged(&kernel).await;
    let bundle = bundles(&kernel, 1).await.remove(0).id;
    until(&kernel, &bundle, WorkItem::waiting_human).await;
    let second = merged(&kernel).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    kernel.human_input(&bundle, "", "next", json!({})).expect("next");
    until(&kernel, &bundle, |item| item.links == vec![first.clone()] && item.waiting_human()).await;
    kernel.human_input(&bundle, "", "next", json!({})).expect("next");
    until(&kernel, &bundle, |item| item.links == vec![first.clone(), second.clone()]).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let item = kernel.item(&bundle).expect("store").expect("item");
    assert!(!item.waiting_human(), "the event already taken does not come back");
}

const TWICE: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "twice", async run(ctx) {
  await ctx.items([]);
  await ctx.waitHuman([]);
  const wanted = { item: "other" };
  const first = await ctx.event("item.step.finished", wanted);
  const next = await ctx.race([ctx.event("item.step.finished", wanted), ctx.sleep(400)]);
  return [first.data.step, next.kind];
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_event_read_back_before_it_was_announced_does_not_reach_the_next_equal_wait() {
    let world = World::new();
    world.workflow("twice", TWICE);
    world.workflow("other", STORY);
    let kernel = world.start().await;
    let id = kernel.create_item("twice", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, WorkItem::waiting_human).await;
    let other = ItemId::from("other");
    let created = domain::workflow::WorkflowEvent::ItemCreated {
        id: other.clone(),
        workflow: "other".into(),
        parent: None,
        input: json!({}),
    };
    let finished = domain::workflow::WorkflowEvent::StepFinished {
        step: "merge".into(),
        branch: None,
        state: domain::workflow::StepState::Passed,
        output: Value::Null,
    };
    world.store().append(&other, &[created]).expect("created");
    let version = world.store().append(&other, std::slice::from_ref(&finished)).expect("finished").version;
    kernel.human_input(&id, "", "next", json!({})).expect("next");
    until(&kernel, &id, |item| item.timers.len() == 1).await;
    let told = crate::progress::told(crate::platform_events::EVENTS, &other, version, &[finished]);
    assert_eq!(kernel.announce(&told[0]).expect("announced"), 0);
    assert_eq!(output(&ended(&kernel, &id).await), json!(["merge", "sleep"]));
}

fn renamed(event: &domain::workflow::WorkflowEvent) -> Option<crate::platform_events::Told> {
    let domain::workflow::WorkflowEvent::Named { title } = event else { return None };
    Some(crate::platform_events::Told { part: "name".into(), data: json!({ "name": title }) })
}

const NAMING: crate::platform_events::Table = &[crate::platform_events::PlatformEvent {
    name: "item.named",
    told: true,
    logged: Some(crate::platform_events::Logged { marker: "named", tells: renamed, after: &[crate::links::GET] }),
}];

const NAMED: &str = r#"import { workflow, on } from "sdk";
export default workflow({ name: "named", triggers: [on("item.named", { name: "nothing" })], async run(ctx) {
  await ctx.items([]);
  await ctx.waitHuman([]);
  const first = await ctx.event("item.named", { item: "other" });
  const next = await ctx.event("item.named", { item: "other" });
  return [first.data.name, next.data.name];
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_new_platform_event_is_heard_live_and_read_back_by_being_declared() {
    let mut world = World::new();
    world.platform = NAMING;
    world.workflow("named", NAMED);
    world.workflow("other", "import { workflow } from \"sdk\";\nexport default workflow({ name: \"other\", async run(ctx) { await ctx.waitHuman([]); } });");
    let kernel = world.start().await;
    assert!(kernel.loads("named").is_ok(), "the catalog knows it");
    let id = kernel.create_item("named", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, WorkItem::waiting_human).await;
    let other = ItemId::from("other");
    let created = domain::workflow::WorkflowEvent::ItemCreated {
        id: other.clone(),
        workflow: "other".into(),
        parent: None,
        input: json!({}),
    };
    kernel.record(&other, &[created]).expect("created");
    let name = |title: &str| [domain::workflow::WorkflowEvent::Named { title: title.into() }];
    kernel.record(&other, &name("before")).expect("named");
    tokio::time::sleep(Duration::from_millis(300)).await;
    kernel.human_input(&id, "", "next", json!({})).expect("next");
    let waiting = |item: &WorkItem| item.pending_effects().count() == 1 && item.effects.len() == 4;
    until(&kernel, &id, waiting).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    kernel.record(&other, &name("after")).expect("named");
    assert_eq!(output(&ended(&kernel, &id).await), json!(["before", "after"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_progress_of_an_item_starts_a_workflow_only_when_the_trigger_s_function_says_so() {
    let world = world();
    let deciding = CHOOSY
        .replace("admits: (member) => member.input.lane === \"kept\" && member.steps.some((run) => run.id === \"merge\")", "")
        .replace("title: \"Bundle\" }", "title: \"Bundle\", when: (event) => event.data.step === \"nothing\" }")
        .replace("triggers: [", "triggers: [on(\"item.step.finished\", {}, { title: \"Never\", when: () => { throw new Error(\"no\"); } }), ");
    world.workflow("bundle", &deciding);
    let kernel = world.start().await;
    merged_in(&kernel, "left").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(bundles_now(&kernel).is_empty(), "no trigger answered true");
}
