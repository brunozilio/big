use jiff::civil::date;
use serde_json::json;
use store::{Application, Binding, Bindings, Repository};

use super::*;
use crate::resources::shadowed;

fn noted(name: &str, step: &str) -> String {
    format!(
        "import {{ workflow, step }} from \"sdk\";\nconst {step} = step({{ name: \"{step}\", async run(ctx) {{ return ctx.pass({{}}); }} }});\nexport default workflow({{ name: \"{name}\", steps: [{step}()] }});\n"
    )
}

fn folder(world: &World, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let place = world.dir.path().join(name);
    for (path, text) in files {
        let file = place.join(brand::DIR).join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }
    std::fs::create_dir_all(&place).expect("folder");
    place
}

fn repository(id: &str, place: &Path) -> Repository {
    Repository { id: id.into(), directory: place.to_string_lossy().into_owned(), ..Repository::default() }
}

fn tracked(id: &str, repositories: Vec<Repository>) -> Application {
    Application {
        id: id.into(),
        name: format!("App {id}"),
        bindings: Bindings::from([("tracker".to_owned(), Binding::new("c1", "XP"))]),
        repositories,
        ..Application::default()
    }
}

fn within(id: &str) -> Value {
    json!({ "application": { "id": id } })
}

fn steps_of(described: &Value) -> String {
    described["workflows"][0]["steps"].to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_repository_of_an_application_counts_in_order_and_the_launch_repository_stays_below_them() {
    let world = World::new();
    world.workflow("plain", &noted("plain", "launched"));
    world.workflow("both", &noted("both", "launched"));
    let first = folder(
        &world,
        "first",
        &[("workflows/same.ts", &noted("same", "first")), ("workflows/only.ts", &noted("only", "first"))],
    );
    let second = folder(
        &world,
        "second",
        &[("workflows/same.ts", &noted("same", "second")), ("workflows/both.ts", &noted("both", "second"))],
    );
    let repositories = vec![repository("one", &first), repository("two", &second)];
    world.store().save_application(&tracked("shop", repositories)).expect("application");
    let kernel = world.start().await;
    let shop = within("shop");
    let names = kernel.workflows_within(&shop);
    for name in ["same", "only", "both", "plain"] {
        assert!(names.contains(&name.to_owned()), "{name} in {names:?}");
    }
    assert!(steps_of(&kernel.describe_within("same", &shop)).contains("first"));
    assert!(steps_of(&kernel.describe_within("both", &shop)).contains("second"));
    assert!(steps_of(&kernel.describe_within("plain", &shop)).contains("launched"));
    assert!(steps_of(&kernel.describe_within("both", &Value::Null)).contains("launched"));
    assert!(!kernel.workflows_within(&Value::Null).contains(&"only".to_owned()));
    let hidden = shadowed(&[first.clone(), second.clone()]);
    let found: Vec<(&str, &Path, &Path)> =
        hidden.iter().map(|one| (one.workflow.as_str(), one.kept.as_path(), one.hidden.as_path())).collect();
    assert_eq!(found, vec![("same", first.as_path(), second.as_path())]);
    let id = kernel.create_item("plain", json!({ "title": "Lançado", "application": { "id": "shop" } })).expect("item");
    let item = until(&kernel, &id, WorkItem::is_ended).await;
    assert_eq!(item.workflow, "plain");
}

const INTAKE: &str = r#"import { workflow, on } from "sdk";
export default workflow({ name: "intake", triggers: [on("tracker.issue.created")], async run(ctx) { return await ctx.waitHuman([]); } });
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_event_of_an_application_starts_the_workflow_only_its_repository_declares() {
    let world = World::new();
    world.workflow("plain", &noted("plain", "launched"));
    let place = folder(&world, "shopfront", &[("workflows/intake.ts", INTAKE)]);
    world.store().save_application(&tracked("shop", vec![repository("web", &place)])).expect("application");
    let kernel = world.start().await;
    let mut created = super::restart::event("t1", "tracker.issue.created", json!({ "title": "Nova" }));
    created.subject = "XP-1".into();
    assert_eq!(kernel.trigger(&created).expect("trigger"), 1);
    let items = kernel.items().expect("items");
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!((kept.workflow.as_str(), &kept.input["application"]["id"]), ("intake", &json!("shop")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_outside_the_application_does_not_see_its_own_workflows() {
    let world = World::new();
    let place = folder(&world, "shopfront", &[("workflows/intake.ts", INTAKE)]);
    let mut shop = tracked("shop", vec![repository("web", &place)]);
    shop.bindings = Bindings::new();
    world.store().save_application(&shop).expect("application");
    let kernel = world.start().await;
    let mut created = super::restart::event("t1", "tracker.issue.created", json!({ "title": "Nova" }));
    created.subject = "XP-2".into();
    assert_eq!(kernel.trigger(&created).expect("trigger"), 0);
}

const STORY: &str = r#"import { workflow, step } from "sdk";
const merge = step({ name: "merge", async run(ctx) { return ctx.pass({}); } });
export default workflow({ name: "story", steps: [merge({})] });
"#;

const GATHER: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "gather",
  triggers: [on("item.step.finished", { data: { step: "merge", state: "passed" } }, { title: "Reunido" })],
  async run(ctx) { return await ctx.waitHuman([]); },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_progress_of_an_item_starts_the_workflow_its_application_declares() {
    let world = World::new();
    world.workflow("story", STORY);
    let place = folder(&world, "shopfront", &[("workflows/gather.ts", GATHER)]);
    world.store().save_application(&tracked("shop", vec![repository("web", &place)])).expect("application");
    let kernel = world.start().await;
    let story =
        kernel.create_item("story", json!({ "title": "História", "application": { "id": "shop" } })).expect("story");
    until(&kernel, &story, WorkItem::is_ended).await;
    let gathered = eventually(|| {
        let items = kernel.items().ok()?;
        items.into_iter().find(|item| item.workflow == "gather")
    })
    .await
    .expect("the application's own workflow starts");
    let kept = kernel.item(&gathered.id).expect("store").expect("item");
    assert_eq!((&kept.input["title"], &kept.input["application"]["id"]), (&json!("Reunido"), &json!("shop")));
}

const NIGHTLY: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "NAME",
  triggers: [on("schedule", { cron: "0 5 * * *", zone: "America/Sao_Paulo", title: "TITLE" })],
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_only_an_application_declares_opens_an_item_of_that_application() {
    let world = World::new();
    world.workflow("daily", &NIGHTLY.replace("NAME", "daily").replace("TITLE", "Diária"));
    let own = NIGHTLY.replace("NAME", "nightly").replace("TITLE", "Noturna");
    let place = folder(&world, "shopfront", &[("workflows/nightly.ts", &own)]);
    world.store().save_application(&tracked("shop", vec![repository("web", &place)])).expect("application");
    let kernel = world.start().await;
    let five = date(2026, 11, 24).at(5, 0, 17, 0).in_tz("America/Sao_Paulo").expect("zoned");
    assert_eq!(kernel.tick_schedules(&five).expect("tick"), 2);
    assert_eq!(kernel.tick_schedules(&five).expect("tick"), 0);
    let mut made: Vec<(String, Value)> = kernel
        .items()
        .expect("items")
        .iter()
        .map(|item| {
            let kept = kernel.item(&item.id).expect("store").expect("item");
            (kept.workflow, kept.input["application"]["id"].clone())
        })
        .collect();
    made.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(made, vec![("daily".to_owned(), Value::Null), ("nightly".to_owned(), json!("shop"))]);
}

const SETTLED: &str = r#"import { workflow } from "sdk";
export default workflow({
  name: "settled",
  reconcile: { status: { on: "ticket", local: "status", rule: "STATUS" } },
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

async fn policies_of(kernel: &Handle) -> Vec<(Value, Option<sync::FieldPolicy>)> {
    use sync::ItemView as _;
    let declared = Arc::new(crate::sink::DeclaredPolicies::new(Arc::downgrade(&kernel.shared)));
    let view = sync::StoreView::declared_by(Arc::clone(&kernel.shared.store), declared);
    let active = view.active().await.expect("active");
    let mut found: Vec<(Value, Option<sync::FieldPolicy>)> = active
        .iter()
        .map(|desired| {
            let item = kernel.item(&desired.item).expect("store").expect("item");
            (item.input["application"]["id"].clone(), desired.policy.field("status").map(|field| field.rule))
        })
        .collect();
    found.sort_by_key(|(application, _)| application.to_string());
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reconcile_policy_comes_from_the_workflow_of_the_item_s_own_application() {
    let world = World::new();
    world.workflow("settled", &SETTLED.replace("STATUS", "local"));
    let remote = folder(&world, "remote", &[("workflows/settled.ts", &SETTLED.replace("STATUS", "remote"))]);
    let local = folder(&world, "plain", &[]);
    world.store().save_application(&tracked("far", vec![repository("r", &remote)])).expect("far");
    world.store().save_application(&tracked("near", vec![repository("n", &local)])).expect("near");
    let kernel = world.start().await;
    for application in ["far", "near"] {
        let input = json!({ "title": application, "application": { "id": application } });
        kernel.create_item("settled", input).expect("item");
    }
    kernel.create_item("settled", json!({ "title": "solto" })).expect("loose");
    let found = policies_of(&kernel).await;
    assert_eq!(
        found,
        vec![
            (json!("far"), Some(sync::FieldPolicy::Remote)),
            (json!("near"), Some(sync::FieldPolicy::Local)),
            (Value::Null, Some(sync::FieldPolicy::Local)),
        ]
    );
}

const OWN_FIELDS: &str = r#"import { workflow } from "sdk";
export default workflow({
  name: "fielded",
  reconcile: { size: { on: "ticket", read: { action: "desk.ticket", args: { id: "$subject" } }, remote: "/fields/size", local: "/size", rule: "remote" }, stage: null },
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_declares_its_own_reconcile_fields_and_nothing_else_is_reconciled() {
    use sync::ItemView as _;
    let world = World::new();
    world.workflow("fielded", OWN_FIELDS);
    let kernel = world.start().await;
    kernel.create_item("fielded", json!({ "title": "t", "size": "small" })).expect("item");
    let declared = Arc::new(crate::sink::DeclaredPolicies::new(Arc::downgrade(&kernel.shared)));
    let view = sync::StoreView::declared_by(Arc::clone(&kernel.shared.store), declared);
    let active = view.active().await.expect("active");
    let policy = &active[0].policy;
    let size = policy.field("size").expect("declared");
    assert_eq!((size.on.as_str(), size.rule), ("ticket", sync::FieldPolicy::Remote));
    assert_eq!(size.read.as_ref().map(|read| read.action.as_str()), Some("desk.ticket"));
    assert!(policy.field("status").is_none() && policy.field("stage").is_none());
    assert_eq!(active[0].values.get("size"), Some(&json!("small")));
}

const SWEPT: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "swept",
  triggers: [on("schedule", { cron: "0 5 * * *", applications: "security", zone: "America/Sao_Paulo", title: "Varrida" })],
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

fn ids(listed: &Value) -> Vec<String> {
    let listed = listed.as_array().cloned().unwrap_or_default();
    listed.iter().filter_map(|repository| repository["id"].as_str().map(str::to_owned)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_s_own_schedule_per_repository_carries_only_the_targeted_repository() {
    let world = World::new();
    let holder = folder(&world, "holder", &[("workflows/swept.ts", SWEPT)]);
    let scanned = folder(&world, "scanned", &[]);
    let mut target = repository("scanned", &scanned);
    target.bindings = Bindings::from([("security".to_owned(), Binding::new("c1", "guid-scanned"))]);
    world.store().save_application(&tracked("shop", vec![repository("holder", &holder), target])).expect("shop");
    let kernel = world.start().await;
    let five = date(2026, 11, 24).at(5, 0, 17, 0).in_tz("America/Sao_Paulo").expect("zoned");
    assert_eq!(kernel.tick_schedules(&five).expect("tick"), 1);
    let items = kernel.items().expect("items");
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(kept.workflow, "swept");
    assert_eq!(ids(&kept.input["application"]["repositories"]), ["scanned"]);
    assert_eq!(kept.input["repositories"], json!(["scanned"]));
    assert!(kernel.shared.script_for(&kept).is_ok(), "the workflow still comes from the application's folders");
    let checkouts: Vec<String> = kernel.shared.checkouts(&kept).into_iter().map(|checkout| checkout.id).collect();
    assert_eq!(checkouts, ["scanned"]);
    let current = crate::application::current(&kernel.shared.store, &kept.input);
    assert_eq!(ids(&current["repositories"]), ["scanned"]);
    assert_eq!(kernel.shared.homes(&kept.input), vec![holder, scanned]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_the_agent_adds_joins_the_scope_of_an_item_limited_to_one_repository() {
    use agent_engine::tools::{Workspace, clients, hosted};
    let world = World::new();
    world.workflow("settled", &SETTLED.replace("STATUS", "local"));
    let first = folder(&world, "first", &[]);
    let second = folder(&world, "second", &[]);
    let added = folder(&world, "added", &[]);
    let application = tracked("shop", vec![repository("first", &first), repository("second", &second)]);
    world.store().save_application(&application).expect("shop");
    let kernel = world.start().await;
    let input = json!({ "title": "t", "application": { "id": "shop" }, "repositories": ["first"] });
    let id = kernel.create_item("settled", input).expect("item");
    let client = clients::fresh();
    let joined = crate::application::joining(&kernel.shared, &id);
    crate::application::offer(client, &kernel.shared.store, "shop".into(), Some(joined));
    let tools = hosted::tools(client);
    let tool = tools.iter().find(|tool| tool.spec().name == crate::application::ADD_REPOSITORY).expect("offered");
    let mut workspace = Workspace::new(&first);
    workspace.credentials.client = client;
    let outcome = tool.run(&json!({ "directory": added.to_string_lossy() }), &workspace);
    clients::release(client);
    assert!(!outcome.is_error, "{}", outcome.content);
    let kept = kernel.item(&id).expect("store").expect("item");
    let names: Vec<String> = kernel.shared.checkouts(&kept).into_iter().map(|checkout| checkout.name).collect();
    assert_eq!(names, ["first", "added"]);
    assert_eq!(kept.input["repositories"].as_array().map(Vec::len), Some(2));
}
