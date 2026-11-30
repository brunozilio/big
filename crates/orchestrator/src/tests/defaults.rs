use domain::workflow::StepState;
use serde_json::json;

use super::*;

const SHIPPED: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({ at: "shipped" }); } });
export default workflow({ name: "shipped", default: true, steps: [noted()] });
"#;

const LOCAL: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({ at: "local" }); } });
export default workflow({ name: "local", default: true, steps: [noted()] });
"#;

const PLAIN: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({ at: "plain" }); } });
export default workflow({ name: "plain", steps: [noted()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_in_the_repository_that_declares_itself_the_default_beats_a_shipped_one() {
    let mut world = World::new();
    world.builtins.push(("workflows/shipped.ts", SHIPPED));
    world.workflow("local", LOCAL);
    world.workflow("plain", PLAIN);
    let kernel = world.start().await;
    assert_eq!(kernel.default_workflow(&Value::Null).as_deref(), Some("local"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shipped_declaration_is_the_default_when_nothing_above_it_declares_one() {
    let mut world = World::new();
    world.builtins.push(("workflows/shipped.ts", SHIPPED));
    world.workflow("plain", PLAIN);
    let kernel = world.start().await;
    assert_eq!(kernel.default_workflow(&Value::Null).as_deref(), Some("shipped"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_declaration_the_name_in_the_configuration_is_the_default() {
    let bare = World::new();
    bare.workflow("plain", PLAIN);
    assert_eq!(bare.start().await.default_workflow(&Value::Null), None);
    let named = World::new();
    named.workflow("plain", PLAIN);
    let configured = PLAIN.replace("name: \"plain\"", &format!("name: {:?}", brand::workflow::DEFAULT.get()));
    named.workflow(brand::workflow::DEFAULT.get(), &configured);
    assert_eq!(named.start().await.default_workflow(&Value::Null).as_deref(), Some(brand::workflow::DEFAULT.get()));
}

const PROVIDED: &str = r#"
import { workflow, step, statusResolver } from "sdk";
statusResolver(async (scope, wanted) => {
  const found = await scope.call("desk", "issue", { issue: scope.provided("ticket") });
  return found.phases ? found.phases[wanted.phase] : null;
});
const ticketOf = (ctx, opts) => {
  const named = opts.sources && opts.sources.ticket;
  return (named ? (ctx.output(named) || {}).ticket : ctx.provided("ticket")) ?? null;
};
const filed = step({
  name: "filed",
  provides: "ticket",
  async run(ctx) {
    const made = await ctx.call("desk", "create_issue", { project: "XP", title: ctx.item.title });
    return ctx.pass({ ticket: made.ref });
  },
});
const unsaid = step({ name: "unsaid", async run(ctx) { return ctx.pass({ ticket: "NOT-1" }); } });
const read = step({ name: "read", async run(ctx, opts) { return ctx.pass({ seen: ticketOf(ctx, opts) }); } });
export default workflow({
  name: "provided",
  steps: [unsaid({ id: "ticket" }), filed({ id: "tracked" }), read({ id: "after", status: { phase: "doing" } }), read({ id: "chosen", sources: { ticket: "ticket" } })],
});
"#;

const SILENT: &str = r#"
import { workflow, step } from "sdk";
const filed = step({ name: "filed", async run(ctx) { return ctx.pass({ ticket: "XP-9" }); } });
const read = step({ name: "read", async run(ctx) { return ctx.pass({ seen: ctx.provided("ticket") ?? null }); } });
export default workflow({ name: "silent", steps: [filed({ id: "ticket" }), read({ id: "after" })] });
"#;

fn seen(item: &WorkItem, step: &str) -> Value {
    item.step(step, Some("main")).map_or(Value::Null, |run| run.output["seen"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_step_that_declares_what_it_provides_gives_it_to_the_steps_after_it_whatever_its_id() {
    let world = World::new();
    world.workflow("provided", PROVIDED);
    world.provider.always("desk.create_issue", json!({ "ref": "XP-1" }));
    world.provider.always("desk.issue", json!({ "phases": { "doing": "Em curso" } }));
    let kernel = world.start().await;
    let id = kernel.create_item("provided", json!({ "title": "Tela de pedidos" })).expect("item");
    let item = until(&kernel, &id, |item| item.is_ended() || item.impediment.is_some()).await;
    assert_eq!(item.step("chosen", Some("main")).map(|run| run.state), Some(StepState::Passed), "{:?}", item.steps);
    assert_eq!(seen(&item, "after"), json!("XP-1"));
    assert_eq!(seen(&item, "chosen"), json!("NOT-1"));
    let calls = world.provider.calls.lock().expect("lock");
    let moved = calls.iter().find(|(name, _, _)| name == "desk.issue").map(|(_, args, _)| args.clone());
    assert_eq!(moved.map(|args| args["issue"].clone()), Some(json!("XP-1")));
    assert_eq!(item.status.as_deref(), Some("Em curso"), "the workflow's own resolver names the status");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_named_like_what_it_returns_provides_nothing_without_the_declaration() {
    let world = World::new();
    world.workflow("silent", SILENT);
    let kernel = world.start().await;
    let id = kernel.create_item("silent", json!({ "title": "Tela de pedidos" })).expect("item");
    let item = until(&kernel, &id, |item| item.is_ended() || item.impediment.is_some()).await;
    assert_eq!(seen(&item, "after"), Value::Null, "{:?}", item.steps);
}

const GATHERS: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "gathers", groups: { link: "join", unlink: "leave" }, steps: [noted()] });
"#;

const SHIPPED_GATHERS: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "shipped", groups: true, steps: [noted()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_that_declares_it_groups_items_is_the_one_bundles_are_made_in() {
    let mut world = World::new();
    world.builtins.push(("workflows/shipped.ts", SHIPPED_GATHERS));
    world.workflow("gathers", GATHERS);
    world.workflow("plain", PLAIN);
    let kernel = world.start().await;
    assert_eq!(kernel.grouping_workflow(&Value::Null).as_deref(), Some("gathers"));
    let declared = kernel.groups("gathers", &Value::Null).expect("gathers groups items");
    assert_eq!((declared.link.as_str(), declared.unlink.as_str()), ("join", "leave"));
    let usual = kernel.groups("shipped", &Value::Null).expect("groups: true groups items with the SDK's commands");
    assert_eq!((usual.link.as_str(), usual.unlink.as_str()), ("link", "unlink"));
    assert_eq!(kernel.groups("plain", &Value::Null), None);
    assert_eq!(kernel.groups("absent", &Value::Null), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_declaration_no_workflow_groups_items() {
    let world = World::new();
    world.workflow("plain", PLAIN);
    world.workflow("local", LOCAL);
    let kernel = world.start().await;
    assert_eq!(kernel.grouping_workflow(&Value::Null), None);
    assert_eq!(kernel.groups("local", &Value::Null), None);
    assert!(!kernel.aside("local", &Value::Null));
}

const ASKS: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "asks", aside: true, steps: [noted()] });
"#;

const SHIPPED_ASKS: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "answers", aside: true, steps: [noted()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_workflow_that_declares_it_answers_side_questions_wins_by_its_layer() {
    let mut world = World::new();
    world.builtins.push(("workflows/answers.ts", SHIPPED_ASKS));
    world.workflow("asks", ASKS);
    world.workflow("plain", PLAIN);
    let kernel = world.start().await;
    assert_eq!(kernel.aside_workflow(&Value::Null).as_deref(), Some("asks"));
    assert!(kernel.aside("asks", &Value::Null));
    assert!(kernel.aside("answers", &Value::Null));
    assert!(!kernel.aside("plain", &Value::Null));
    assert!(!kernel.aside("absent", &Value::Null));
}

fn own(world: &World, name: &str, files: &[(&str, &str)]) -> Value {
    let folder = world.dir.path().join(name);
    for (path, text) in files {
        let file = folder.join(brand::DIR).join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }
    let repositories = json!([{ "id": name, "directory": folder.to_string_lossy() }]);
    json!({ "application": { "id": name, "repositories": repositories } })
}

const OWN_DEFAULT: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "own", default: true, aside: true, groups: { link: "add", unlink: "drop" }, steps: [noted()] });
"#;

const SHARED_ALL: &str = r#"
import { workflow, step } from "sdk";
const noted = step({ name: "noted", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "shared", default: true, aside: true, groups: true, steps: [noted()] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_application_s_own_workflows_win_its_choices_and_others_keep_the_shared_ones() {
    let mut world = World::new();
    world.builtins.push(("workflows/shared.ts", SHARED_ALL));
    world.workflow("plain", PLAIN);
    let mine = own(&world, "mine", &[("workflows/own.ts", OWN_DEFAULT)]);
    let bare = own(&world, "bare", &[]);
    let kernel = world.start().await;
    assert_eq!(kernel.default_workflow(&mine).as_deref(), Some("own"));
    assert_eq!(kernel.grouping_workflow(&mine).as_deref(), Some("own"));
    assert_eq!(kernel.aside_workflow(&mine).as_deref(), Some("own"));
    let commands = kernel.groups("own", &mine).expect("own groups items");
    assert_eq!((commands.link.as_str(), commands.unlink.as_str()), ("add", "drop"));
    assert!(kernel.aside("own", &mine));
    assert!(kernel.workflows_within(&mine).contains(&"own".to_owned()));
    for elsewhere in [&bare, &Value::Null] {
        assert_eq!(kernel.default_workflow(elsewhere).as_deref(), Some("shared"));
        assert_eq!(kernel.grouping_workflow(elsewhere).as_deref(), Some("shared"));
        assert_ne!(kernel.aside_workflow(elsewhere).as_deref(), Some("own"));
        assert_eq!(kernel.groups("own", elsewhere), None);
        assert!(!kernel.workflows_within(elsewhere).contains(&"own".to_owned()));
    }
}
