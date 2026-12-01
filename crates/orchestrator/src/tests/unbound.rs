use domain::workflow::StepState;
use serde_json::json;

use super::*;

const UNBOUND: &str = r#"
import { workflow, step } from "sdk";
import { unbound } from "workflows/steps/context.js";
import { projectOf } from "sdk/bindings.js";
const planned = step({ name: "planned", async run(ctx) { return ctx.pass({ title: "Tela de pedidos" }); } });
const filed = step({
  name: "file",
  async run(ctx, opts) {
    const capability = opts.capability ?? "desk";
    if (unbound(ctx, {}, capability)) return ctx.skip({ reason: `no ${capability} project bound` });
    const chosen = projectOf(ctx.item.application, capability);
    const made = await ctx.call(capability, "create_issue", { project: chosen.project, title: ctx.item.title }, { connection: chosen.connection });
    return ctx.pass({ issue: made.ref });
  },
});
export default workflow({ name: "unbound", steps: [planned({ status: { category: "todo" } }), filed({ id: "ticket" }), filed({ id: "cases", capability: "tests" })] });
"#;

fn desk_calls(world: &World) -> Vec<String> {
    let calls = world.provider.calls.lock().expect("lock");
    calls.iter().filter(|(name, _, _)| name.starts_with("desk.")).map(|(name, _, _)| name.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_without_the_bindings_the_steps_need_skips_them_and_never_touches_the_tools() {
    let world = World::new();
    world.workflow("unbound", UNBOUND);
    world.provider.then("desk.schema", Reply::Fail(ActionError::blocked("Choose the project.")));
    let kernel = world.start().await;
    let input = json!({ "title": "Tela de pedidos", "application": { "id": "app", "name": "XPTO", "bindings": {}, "repositories": [] } });
    let id = kernel.create_item("unbound", input).expect("item");
    let item = until(&kernel, &id, |item| item.is_ended() || item.impediment.is_some() || item.waiting_human()).await;
    assert!(item.impediment.is_none(), "{:?}", item.impediment);
    assert!(item.is_ended(), "{:?}", item.steps);
    assert_eq!(item.step("planned", Some("main")).map(|run| run.state), Some(StepState::Passed));
    assert_eq!(item.step("ticket", Some("main")).map(|run| run.state), Some(StepState::Skipped));
    assert_eq!(item.step("cases", Some("main")).map(|run| run.state), Some(StepState::Skipped));
    assert_eq!(desk_calls(&world), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_bound_to_a_desk_project_still_opens_the_ticket_there() {
    let world = World::new();
    world.workflow("unbound", UNBOUND);
    world.provider.always("desk.create_issue", json!({ "ref": "XP-1" }));
    let kernel = world.start().await;
    let bindings = json!({ "desk": { "connection": "c1", "value": "XP" } });
    let input = json!({ "title": "Tela de pedidos", "project": "XP", "connection": "c1",
        "application": { "id": "app", "name": "XPTO", "bindings": bindings, "repositories": [] } });
    let id = kernel.create_item("unbound", input).expect("item");
    until(&kernel, &id, |item| item.step("ticket", Some("main")).is_some_and(|run| run.state == StepState::Passed))
        .await;
    let created =
        world.provider.calls.lock().expect("lock").iter().find(|(name, _, _)| name == "desk.create_issue").cloned();
    assert_eq!(created.map(|(_, args, _)| args["project"].clone()), Some(json!("XP")));
}

const LATER: &str = r#"
import { workflow, step } from "sdk";
import { unbound } from "workflows/steps/context.js";
import { projectOf } from "sdk/bindings.js";
const waiting = step({ name: "waiting", async run(ctx) { await ctx.waitHuman([]); return ctx.pass({ seen: Object.keys(ctx.item.application.bindings || {}) }); } });
const filed = step({
  name: "file",
  async run(ctx, opts) {
    const capability = opts.capability ?? "desk";
    if (unbound(ctx, {}, capability)) return ctx.skip({ reason: `no ${capability} project bound` });
    const chosen = projectOf(ctx.item.application, capability);
    const made = await ctx.call(capability, "create_issue", { project: chosen.project, title: ctx.item.title }, { connection: chosen.connection });
    return ctx.pass({ issue: made.ref });
  },
});
export default workflow({ name: "later", steps: [waiting(), filed({ id: "ticket" })] });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_project_bound_while_the_item_runs_is_used_by_the_steps_that_start_after_it() {
    let world = World::new();
    world.workflow("later", LATER);
    world.provider.always("desk.create_issue", json!({ "ref": "XP-7" }));
    let mut application = store::Application { id: "app".into(), name: "XPTO".into(), ..store::Application::default() };
    world.store().save_application(&application).expect("app");
    let kernel = world.start().await;
    let input = json!({ "title": "Tela de pedidos", "application": { "id": "app", "name": "XPTO", "bindings": {}, "repositories": [] } });
    let id = kernel.create_item("later", input).expect("item");
    until(&kernel, &id, WorkItem::waiting_human).await;
    application.bindings = store::Bindings::from([("desk".to_owned(), store::Binding::new("c1", "XP"))]);
    world.store().save_application(&application).expect("bound");
    kernel.human_input(&id, "waiting", "ok", json!({})).expect("answer");
    let item = until(&kernel, &id, |item| item.is_ended() || item.impediment.is_some()).await;
    assert_eq!(item.step("waiting", Some("main")).map(|run| run.output["seen"].clone()), Some(json!([])));
    assert_eq!(item.step("ticket", Some("main")).map(|run| run.state), Some(StepState::Passed), "{:?}", item.steps);
    let created =
        world.provider.calls.lock().expect("lock").iter().find(|(name, _, _)| name == "desk.create_issue").cloned();
    assert_eq!(created.map(|(_, args, _)| args["project"].clone()), Some(json!("XP")));
}

const WHEREABOUTS: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "whereabouts",
  async run(ctx) {
    const ran = await ctx.exec("pwd; cat README 2>/dev/null");
    const mine = await ctx.agent("worker", "look");
    const still = await ctx.agent("worker", "look in place", { inPlace: true });
    return { at: ran.stdout, mine: mine.text, still: still.text };
  },
});
"#;

async fn whereabouts(kernel: &Handle, owner: &str) -> (String, String) {
    let git = json!({ "": { "head": "same/branch" } });
    let input = json!({ "title": "x", "creator": owner, "git": git });
    let id = kernel.create_item("whereabouts", input).expect("item");
    let item = ended(kernel, &id).await;
    (output(&item)["at"].as_str().unwrap_or_default().to_owned(), id.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn with_several_people_an_item_without_an_application_works_in_a_place_of_its_own_person() {
    brand::tenants::force(true);
    let mut world = World::new();
    world.workflow("whereabouts", WHEREABOUTS);
    world.init_git();
    let kernel = world.start().await;
    let (ana, of_ana) = whereabouts(&kernel, "ana").await;
    let (again, _) = whereabouts(&kernel, "ana").await;
    let (bia, _) = whereabouts(&kernel, "bia").await;
    assert!(!ana.contains("oi"), "the launch folder was brought: {ana}");
    assert_eq!(ana, again, "the same branch of the same person");
    assert_ne!(ana, bia, "another person never enters it by naming the same branch");
    let data = world.dir.path().join("data").canonicalize().expect("data");
    let launch = world.repo().canonicalize().expect("repo");
    for request in world.engine.requests() {
        let cwd = request.session.cwd.canonicalize().unwrap_or(request.session.cwd);
        assert!(cwd.starts_with(&data) && cwd != data && !cwd.starts_with(&launch), "{}", cwd.display());
    }
    let scratch = data.join("scratch").join(&of_ana);
    assert!(world.engine.requests().iter().any(|request| request.session.cwd.ends_with(format!("scratch/{of_ana}"))));
    assert!(scratch.is_dir());
    let secrets = kernel.shared.home(&json!({ "title": "x" }));
    assert_eq!(secrets, None, "the launch folder is nobody's home");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_without_an_application_never_works_in_the_folder_the_server_was_started_in() {
    let mut world = World::new();
    world.workflow("whereabouts", WHEREABOUTS);
    world.init_git();
    let kernel = world.start().await;
    let (at, _) = whereabouts(&kernel, "local").await;
    let launch = world.repo().canonicalize().expect("repo");
    assert!(!at.lines().skip(1).any(|line| line.contains("oi")), "the launch folder was brought: {at}");
    for request in world.engine.requests() {
        let cwd = request.session.cwd.canonicalize().unwrap_or(request.session.cwd);
        assert!(!cwd.starts_with(&launch), "{}", cwd.display());
    }
    assert_eq!(kernel.shared.home(&json!({ "title": "x" })), None);
}

const TALK: &str = r#"
import { workflow } from "sdk";
export default workflow({ name: "talk", async run(ctx) { return (await ctx.agent("worker", "look", { inPlace: true })).text; } });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_in_a_group_reads_every_application_of_that_group_and_no_other() {
    let world = World::new();
    world.workflow("talk", TALK);
    let folder = |name: &str| {
        let made = world.dir.path().join(name);
        std::fs::create_dir_all(&made).expect("folder");
        made
    };
    let (api, portal, other) = (folder("api"), folder("portal"), folder("other"));
    for (id, group, place) in [("api", "group:shop", &api), ("portal", "group:shop", &portal), ("x", "group:x", &other)]
    {
        let repository =
            store::Repository { id: id.into(), directory: place.to_string_lossy().into(), ..Default::default() };
        let application =
            store::Application { id: id.into(), name: id.into(), repositories: vec![repository], ..Default::default() };
        world.store().save_application(&application).expect("application");
        world.store().set_owner(store::ownership::APPLICATION, id, group).expect("owner");
    }
    let kernel = world.start().await;
    let id = kernel.create_item("talk", json!({ "title": "x", "inGroup": "group:shop" })).expect("item");
    ended(&kernel, &id).await;
    let requests = world.engine.requests();
    let session = &requests.first().expect("ran").session;
    let mut seen: Vec<_> = session.add_dirs.iter().cloned().chain([session.cwd.clone()]).collect();
    seen.sort();
    assert_eq!(seen, [api, portal]);
    let told = session.append_system.clone().unwrap_or_default();
    assert!(told.contains("(`portal`)") && !told.contains("(`x`)"), "{told}");
}
