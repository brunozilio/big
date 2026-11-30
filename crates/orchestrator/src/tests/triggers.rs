use serde_json::json;
use store::{Application, Binding, Bindings, Repository};

use super::*;

const WAITS: &str = "export default workflow({ name: \"NAME\", branches, triggers: [on(\"KIND\")], async run(ctx) { return await ctx.waitHuman([]); } });";

fn waiting(world: &World, name: &str, kind: &str) {
    world.write("branches.ts", BRANCHES);
    let body = WAITS.replace("NAME", name).replace("KIND", kind);
    world.workflow(
        name,
        &format!("import {{ workflow, on }} from \"sdk\";\nimport {{ branches }} from \"../branches.ts\";\n{body}"),
    );
}

fn checkout(world: &World) -> Application {
    Application {
        id: "app".into(),
        name: "Checkout".into(),
        bindings: Bindings::from([("desk".to_owned(), Binding::new("c1", "BIG"))]),
        repositories: vec![Repository {
            id: "web".into(),
            bindings: Bindings::from([("host".to_owned(), Binding::new("c1", "o/r"))]),
            directory: world.repo().to_string_lossy().into_owned(),
            ..Repository::default()
        }],
        ..Application::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_about_a_repository_lands_in_its_application_on_the_branches_the_event_names() {
    let world = World::new();
    world.store().save_application(&checkout(&world)).expect("application");
    waiting(&world, "fixes", "host.review.submitted");
    let kernel = world.start().await;
    let data = json!({ "repo": "o/r", "head": "feat/cache", "base": "develop", "title": "Ajustar cache", "verdict": "request_changes" });
    let mut review = super::restart::event("r1", "host.review.submitted", data);
    review.subject = "o/r#12".into();
    assert_eq!(kernel.trigger(&review).expect("trigger"), 1);
    let items = kernel.items().expect("items");
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(kept.input["application"]["id"], "app");
    assert_eq!(kept.input["sources"][0]["repository"], "web");
    let steps = json!([{ "from": "next", "into": "main" }]);
    assert_eq!(
        kept.input["git"],
        json!({ "web": { "head": "feat/cache", "base": "develop", "label": "lane", "steps": steps } }),
        "what the event names wins and the workflow's rule fills the rest"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_lands_in_the_application_bound_to_that_connection() {
    let world = World::new();
    world.store().save_application(&checkout(&world)).expect("application");
    waiting(&world, "intake", "desk.ticket.created");
    let kernel = world.start().await;
    let mut created = super::restart::event("t1", "desk.ticket.created", json!({ "title": "Nova" }));
    created.subject = "BIG-9".into();
    assert_eq!(kernel.trigger(&created).expect("trigger"), 1);
    let items = kernel.items().expect("items");
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(kept.input["application"]["id"], "app");
    assert_eq!(kept.input["git"]["web"]["head"], "lane/BIG-9-nova", "the workflow's branch rule names the branch");
    assert_eq!(kept.input["git"]["web"]["base"], "next");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_about_something_an_open_activity_already_holds_starts_nothing() {
    let world = World::new();
    waiting(&world, "holder", "nothing.ever");
    waiting(&world, "intake", "desk.ticket.created");
    let kernel = world.start().await;
    kernel.create_item("holder", json!({ "made": { "ticket": "BIG-70" } })).expect("item");
    let mut created = super::restart::event("t1", "desk.ticket.created", json!({ "title": "Criada pelo app" }));
    created.subject = "BIG-70".into();
    assert_eq!(kernel.trigger(&created).expect("trigger"), 0);
    created.subject = "BIG-71".into();
    assert_eq!(kernel.trigger(&created).expect("trigger"), 1);
}

const KEPT: &str = r#"import { on } from "sdk";
export default on("desk.ticket.created", {}, { name: "urgent", title: "Urgente", when: async (event) => event.data.priority === "high" });
"#;

const BROKEN: &str = r#"import { on } from "sdk";
export default on("desk.ticket.created", {}, { name: "broken", when: (event) => event.data.missing.field === 1 });
"#;

fn ticket(id: &str, priority: &str) -> connectors::ExternalEvent {
    let data = json!({ "title": id, "priority": priority });
    let mut event = super::restart::event(id, "desk.ticket.created", data);
    event.subject = id.into();
    event
}

fn listening(world: &World, name: &str, triggers: &[&str]) {
    let imports: String =
        triggers.iter().map(|one| format!("import {one} from \"./triggers/{one}.ts\";\n")).collect();
    let listed = triggers.join(", ");
    world.workflow(
        name,
        &format!("import {{ workflow }} from \"sdk\";\n{imports}export default workflow({{ name: \"{name}\", triggers: [{listed}], async run(ctx) {{ return await ctx.waitHuman([]); }} }});"),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_kept_in_its_own_file_decides_with_its_function_whether_the_event_starts_the_workflow() {
    let world = World::new();
    world.write("workflows/triggers/urgent.ts", KEPT);
    listening(&world, "intake", &["urgent"]);
    let kernel = world.start().await;
    assert_eq!(kernel.trigger(&ticket("BIG-1", "low")).expect("trigger"), 0);
    assert_eq!(kernel.trigger(&ticket("BIG-2", "high")).expect("trigger"), 1);
    let names = kernel.workflows_within(&serde_json::Value::Null);
    assert!(names.contains(&"intake".to_owned()), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("urgent") || name.contains("steps") || name.contains("triggers")), "{names:?}");
    let shape = kernel.describe_within("intake", &serde_json::Value::Null)["workflows"][0].clone();
    assert_eq!((&shape["triggers"][0]["name"], &shape["triggers"][0]["when"]), (&json!("urgent"), &json!(true)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_whose_function_fails_does_not_fire_and_the_others_still_do() {
    let world = World::new();
    world.write("workflows/triggers/urgent.ts", KEPT);
    world.write("workflows/triggers/broken.ts", BROKEN);
    listening(&world, "failing", &["broken"]);
    listening(&world, "both", &["broken", "urgent"]);
    let kernel = world.start().await;
    assert_eq!(kernel.trigger(&ticket("BIG-3", "low")).expect("trigger"), 0);
    assert_eq!(kernel.trigger(&ticket("BIG-4", "high")).expect("trigger"), 1);
    assert_eq!(kernel.items().expect("items")[0].workflow, "both");
}

#[test]
fn a_schedule_with_a_function_and_a_trigger_of_a_newer_version_are_refused() {
    let repo = tempfile::tempdir().expect("repo");
    let workflows = repo.path().join("workflows");
    std::fs::create_dir_all(&workflows).expect("workflows");
    let refused = |trigger: &str| {
        let source = format!("import {{ workflow, on }} from \"sdk\";\nexport default workflow({{ name: \"timed\", triggers: [{trigger}] }});\n");
        std::fs::write(workflows.join("timed.ts"), source).expect("workflow");
        let resources = crate::resources::Resources::new(
            Some(repo.path().to_path_buf()),
            None,
            std::sync::Arc::new(content::builtin_text),
        );
        let script = match crate::activation::Script::load(&resources, "timed") {
            Ok(script) => script,
            Err(error) => return error,
        };
        let trigger = &script.described["workflows"][0]["triggers"][0];
        let kind = trigger["kind"].as_str().unwrap_or_default();
        crate::triggers::decidable(crate::platform_events::EVENTS, kind, trigger).err().unwrap_or_default()
    };
    let timed = refused("on(\"schedule\", { cron: \"0 9 * * 1\" }, { when: () => true })");
    assert!(timed.contains("schedule") && timed.contains("when"), "{timed}");
    assert!(refused("on(\"x.happened\", {}, { when: \"always\" })").contains("when must be a function"));
    let newer = refused("{ schema_version: 99, type: \"trigger\", kind: \"x.happened\", filter: {} }");
    assert!(newer.contains("schema_version 99"), "{newer}");
    assert_eq!(refused("on(\"schedule\", { cron: \"0 9 * * 1\" })"), "");
}
