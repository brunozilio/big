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
