use serde_json::json;

use super::restart::event;
use super::*;

const FLOW: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "follow", async run(ctx) {
  const read = await ctx.call("line", "run", { run: "r1" });
  await ctx.waitHuman([]);
  const raced = await ctx.race([ctx.event("line.run.finished", { subject: "r1" }), ctx.sleep(read.patience ?? 60000)]);
  return raced.kind === "event" ? raced.value.id : "nothing";
} });
"#;

pub fn world(after: Value) -> World {
    let world = World::new();
    world.provider.declare(json!([{
        "name": "fake.run.finished", "capability": "line", "aliases": ["line.run.finished"],
        "schema": { "type": "object", "properties": { "run": { "type": "string" }, "updated": { "type": "string" }, "state": { "type": "string" } } },
        "after": after,
    }]));
    world.workflow("follow", FLOW);
    world
}

pub fn versioned() -> Value {
    json!([{
        "action": "line.run", "same": { "/subject": "/result/ref" },
        "version": { "event": "/data/updated", "read": "/result/updated" },
    }])
}

pub fn finished(id: &str, run: &str, updated: &str) -> connectors::ExternalEvent {
    let mut found = event(id, "fake.run.finished", json!({ "updated": updated }));
    found.subject = run.into();
    found.aliases = vec!["line.run.finished".into()];
    found
}

pub const READ: &str = "2026-01-01T10:00:00Z";
pub const BEFORE: &str = "2026-01-01T09:00:00Z";
const AFTER: &str = "2026-01-01T11:00:00Z";

async fn read(world: &World, patience: u64) -> (Handle, ItemId) {
    world.provider.always("line.run", json!({ "ref": "r1", "updated": READ, "patience": patience }));
    let kernel = world.start().await;
    let id = kernel.create_item("follow", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, WorkItem::waiting_human).await;
    (kernel, id)
}

fn go(kernel: &Handle, id: &ItemId) {
    kernel.human_input(id, "", "next", json!({})).expect("next");
}

async fn waited(kernel: &Handle, id: &ItemId) -> Value {
    output(&ended(kernel, id).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_between_the_read_its_connector_anchors_it_on_and_the_wait_reaches_the_wait() {
    let (kernel, id) = read(&world(versioned()), 60_000).await;
    assert_eq!(kernel.deliver_event(&finished("new", "r1", AFTER)).expect("deliver"), 0);
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("new"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undeclared_event_keeps_the_window_of_the_wait() {
    let (kernel, id) = read(&world(json!([])), 300).await;
    kernel.deliver_event(&finished("new", "r1", AFTER)).expect("deliver");
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("nothing"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_result_the_read_already_passed_is_not_returned_before_or_during_the_wait() {
    let (kernel, id) = read(&world(versioned()), 60_000).await;
    kernel.deliver_event(&finished("previous", "r1", BEFORE)).expect("deliver");
    kernel.deliver_event(&finished("seen", "r1", READ)).expect("deliver");
    kernel.deliver_event(&finished("elsewhere", "r2", AFTER)).expect("deliver");
    go(&kernel, &id);
    until(&kernel, &id, |item| item.timers.len() == 1).await;
    let late = finished("late", "r1", BEFORE);
    assert_eq!(kernel.deliver_event(&late).expect("deliver"), 0, "a late older result does not wake it");
    let woke =
        eventually(|| (kernel.deliver_event(&finished("new", "r1", AFTER)).expect("deliver") == 1).then_some(()));
    assert!(woke.await.is_some());
    assert_eq!(waited(&kernel, &id).await, json!("new"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_kept_before_the_read_is_not_in_its_window_even_without_a_version() {
    let after = json!([{ "action": "line.run", "same": { "/subject": "/result/ref" } }]);
    let world = world(after);
    let kernel = world.start().await;
    kernel.deliver_event(&finished("previous", "r1", BEFORE)).expect("deliver");
    drop(kernel);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (kernel, id) = read(&world, 60_000).await;
    let mut new = finished("new", "r1", BEFORE);
    new.at = jiff::Timestamp::now();
    kernel.deliver_event(&new).expect("deliver");
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("new"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_version_what_happened_before_the_read_is_not_returned_even_when_it_arrives_after() {
    let world = world(json!([{ "action": "line.run", "same": { "/subject": "/result/ref" } }]));
    let (kernel, id) = read(&world, 300).await;
    let mut late = finished("late", "r1", BEFORE);
    late.at = jiff::Timestamp::now() - jiff::SignedDuration::from_secs(60);
    kernel.deliver_event(&late).expect("deliver");
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("nothing"));
}

fn tied(id: &str, state: &str) -> connectors::ExternalEvent {
    let mut found = finished(id, "r1", READ);
    found.data["state"] = json!(state);
    found
}

async fn read_in_the_second_it_changed(events: &[connectors::ExternalEvent]) -> Value {
    let mut after = versioned();
    after[0]["version"]["ties"] =
        json!([{ "event": "/data/state", "read": "/result/state", "order": ["queued", "running", "passed"] }]);
    let world = world(after);
    world.provider.always("line.run", json!({ "ref": "r1", "updated": READ, "state": "running", "patience": 300 }));
    let kernel = world.start().await;
    let id = kernel.create_item("follow", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, WorkItem::waiting_human).await;
    for event in events {
        kernel.deliver_event(event).expect("deliver");
    }
    go(&kernel, &id);
    waited(&kernel, &id).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finish_in_the_second_of_the_read_is_read_back_and_what_the_read_already_showed_is_not() {
    let told = [tied("before", "queued"), tied("shown", "running"), tied("new", "passed")];
    assert_eq!(read_in_the_second_it_changed(&told).await, json!("new"));
    assert_eq!(read_in_the_second_it_changed(&told[..2]).await, json!("nothing"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_survives_a_restart_between_the_read_and_the_wait() {
    let world = world(versioned());
    let (kernel, id) = read(&world, 60_000).await;
    kernel.deliver_event(&finished("new", "r1", AFTER)).expect("deliver");
    crash(kernel).await;
    let kernel = world.start().await;
    until(&kernel, &id, WorkItem::waiting_human).await;
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("new"));
}

const AGAIN: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "follow", async run(ctx) {
  const read = await ctx.call("line", "run", { run: "r1" });
  await ctx.waitHuman([]);
  const first = await ctx.event("line.run.finished", { subject: "r1" });
  const again = await ctx.race([ctx.event("line.run.finished", { subject: "r1" }), ctx.sleep(300)]);
  return [first.id, again.kind];
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_event_an_equal_wait_took_is_not_read_back_again() {
    let world = world(versioned());
    world.workflow("follow", AGAIN);
    let (kernel, id) = read(&world, 0).await;
    kernel.deliver_event(&finished("new", "r1", AFTER)).expect("deliver");
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!(["new", "sleep"]));
}

const ANY: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "follow", async run(ctx) {
  await ctx.call("line", "run", { run: "r1" });
  await ctx.waitHuman([]);
  const raced = await ctx.race([ctx.event("line.run.finished", {}), ctx.sleep(300)]);
  return raced.kind === "event" ? raced.value.id : "nothing";
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_window_opens_only_for_the_resource_the_read_showed() {
    let world = world(versioned());
    world.workflow("follow", ANY);
    let (kernel, id) = read(&world, 0).await;
    kernel.deliver_event(&finished("elsewhere", "r2", AFTER)).expect("deliver");
    let mut other = finished("account", "r1", AFTER);
    other.connection = ConnectionId::from("c2");
    kernel.deliver_event(&other).expect("deliver");
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("nothing"));
}

const REREAD: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "follow", async run(ctx) {
  await ctx.call("line", "run", { run: "r1" });
  await ctx.call("line", "run", { run: "r2" });
  await ctx.waitHuman([]);
  await ctx.call("line", "run", { run: "r1" });
  const raced = await ctx.race([ctx.event("line.run.finished", {}), ctx.sleep(300)]);
  return raced.kind === "event" ? raced.value.id : "nothing";
} });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn reading_again_moves_the_window_of_that_resource_past_what_came_before() {
    let world = world(json!([{ "action": "line.run", "same": { "/subject": "/args/run" } }]));
    world.workflow("follow", REREAD);
    let (kernel, id) = read(&world, 0).await;
    kernel.deliver_event(&finished("shown", "r1", AFTER)).expect("deliver");
    tokio::time::sleep(Duration::from_millis(20)).await;
    go(&kernel, &id);
    assert_eq!(waited(&kernel, &id).await, json!("nothing"));
}
