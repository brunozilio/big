use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata};

use crate::activation::Script;
use crate::resources::Resources;

const OLD: &str = r#"
import { workflow } from "sdk";
import { draft, deliver } from "sdk/steps";

export default workflow({
  name: "velho",
  steps: [draft({ agent: "drafter" }), deliver()],
});
"#;

const MOVED: &str = r#"{ "schema_version": 1, "exports": [{ "from": "sdk/steps/index.js", "to": "packages/kit/index.js",
  "names": ["draft"], "becomes": { "draft": "sdk/steps/general.js" }, "alias": "sdk/steps/kit.js" }] }"#;

pub(crate) fn with_table(table: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("content folder");
    std::fs::write(folder.path().join(content::retired::TABLE), table).expect("table");
    assert!(content::use_folder(folder.path().to_path_buf()).is_ok(), "one content folder per test process");
    folder
}

#[derive(Clone, Default)]
pub(crate) struct Heard(pub(crate) Arc<Mutex<Vec<String>>>);

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl tracing::Subscriber for Heard {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut line = Line(String::new());
        event.record(&mut line);
        self.0.lock().expect("lock").push(line.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[test]
fn an_old_workflow_that_imports_a_name_that_moved_still_loads_and_is_warned() {
    let _folder = with_table(MOVED);
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("workflows/velho.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, OLD).expect("write");
    let resources = Resources::new(Some(dir.path().to_path_buf()), None, Arc::new(content::builtin_text));
    let heard = Heard::default();
    let loaded = tracing::subscriber::with_default(heard.clone(), || Script::load(&resources, "velho"));
    let script = loaded.expect("the old workflow still loads");
    let steps = script.described["workflows"][0]["steps"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&str> = steps.iter().filter_map(|step| step["step"].as_str()).collect();
    assert_eq!(kinds, ["draft", "deliver"], "the name still means what the module offers today");
    let lines = heard.0.lock().expect("lock").clone();
    let warned = lines.iter().find(|line| line.contains("leave this module soon")).cloned().unwrap_or_default();
    assert!(warned.contains("draft") && !warned.contains("deliver") && warned.contains("workflows/velho.ts"), "{lines:?}");
    assert!(
        lines.iter().any(|line| line.contains("sdk/steps/general.js") && line.contains("name=draft")),
        "{lines:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_wait_whose_blocks_still_name_pr_shows_the_change_through_the_code_capability() {
    let world = super::World::new();
    let blocks = r#"[{ type: "merge", pr: "o/r#9", methods: ["squash"] }, { type: "change", pr: "o/r#9" }]"#;
    let source = format!(
        "import {{ workflow, step }} from \"sdk\";\nconst only = step({{ name: \"only\", async run(ctx) {{ await ctx.waitHuman({blocks}); return ctx.pass(1); }} }});\nexport default workflow({{ name: \"antigo\", steps: [only()] }});\n"
    );
    world.workflow("antigo", &source);
    let kernel = world.start().await;
    let id = kernel.create_item("antigo", serde_json::json!({})).expect("item");
    let waiting = |item: &domain::workflow::WorkItem| {
        item.step("only", Some("main")).is_some_and(|run| run.state == domain::workflow::StepState::WaitingHuman)
    };
    super::until(&kernel, &id, waiting).await;
    let view = kernel.step_view(&id, "only", None).await.expect("view");
    for block in view.blocks.as_array().into_iter().flatten() {
        assert_eq!(block["change"], "o/r#9", "{block}");
        assert_eq!(block["capability"], connectors::contracts::CODE, "{block}");
    }
    assert_eq!(view.blocks[0]["methods"], serde_json::json!(["squash"]));
    assert_eq!(view.blocks.as_array().map(Vec::len), Some(2));
}

const LINKED_TABLE: &str = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/steps/pack.js", "to": "packages/kit/pack.js" }],
  "exports": [{ "from": "sdk/steps/index.js", "to": "packages/kit/index.js", "names": ["build", "ship"] }] }"#;

const KIT_STEP: &str = r#"import { step } from "sdk";
export default step({ name: "build", async run(ctx) { return ctx.pass(1); } });
"#;

const KIT_INDEX: &str = r#"export { default as build } from "./build.js";
export { default as ship } from "./build.js";
"#;

const LINKED_OLD: &str = r#"
import { workflow } from "sdk";
import { draft, build } from "sdk/steps";
import pack from "sdk/steps/pack.js";

export default workflow({
  name: "ligado",
  steps: [draft({ agent: "drafter" }), build(), pack()],
});
"#;

#[test]
fn a_linked_folder_s_redirects_are_honored_together_with_the_shipped_steps() {
    let linked = tempfile::tempdir().expect("linked");
    std::fs::create_dir_all(linked.path().join("packages/kit")).expect("dir");
    std::fs::write(linked.path().join(content::retired::TABLE), LINKED_TABLE).expect("table");
    std::fs::write(linked.path().join("packages/kit/build.js"), KIT_STEP).expect("step");
    std::fs::write(linked.path().join("packages/kit/pack.js"), KIT_STEP.replace("build", "pack")).expect("step");
    std::fs::write(linked.path().join("packages/kit/index.js"), KIT_INDEX).expect("index");
    assert!(content::use_links(vec![linked.path().to_path_buf()]).is_ok(), "one set of links per test process");
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("workflows/ligado.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, LINKED_OLD).expect("write");
    let resources = Resources::new(Some(dir.path().to_path_buf()), None, Arc::new(content::builtin_text));
    let heard = Heard::default();
    let loaded = tracing::subscriber::with_default(heard.clone(), || Script::load(&resources, "ligado"));
    let script = loaded.expect("the old workflow loads through the linked redirects");
    let steps = script.described["workflows"][0]["steps"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&str> = steps.iter().filter_map(|step| step["step"].as_str()).collect();
    assert_eq!(kinds, ["draft", "build", "pack"]);
    let lines = heard.0.lock().expect("lock").clone();
    assert!(lines.iter().any(|line| line.contains("leave this module soon") && line.contains("build")), "{lines:?}");
    assert!(
        lines.iter().any(|line| line.contains("was redirected") && line.contains("packages/kit/pack.js")),
        "{lines:?}"
    );
}

const STAR_TABLE: &str = r#"{ "schema_version": 1, "exports": [
  { "from": "sdk/steps/index.js", "to": "packages/kit/index.js", "names": ["build"] },
  { "from": "lib/old.js", "to": "packages/kit/index.js", "names": ["build"] }] }"#;

const STAR_FILES: [(&str, &str); 6] = [
    ("packages/kit/build.js", KIT_STEP),
    ("packages/kit/index.js", "export { default as build } from \"./build.js\";\n"),
    ("lib/old.js", "export default \"rotulado\";\nexport const kept = 1;\n"),
    ("lib/all.ts", "export * from \"sdk/steps\";\n"),
    ("lib/some.ts", "export { build as made, draft } from \"sdk/steps\";\n"),
    ("lib/none.ts", "export * from \"sdk\";\n"),
];

fn star_kinds(name: &str, source: &str) -> (Vec<String>, Vec<String>, serde_json::Value) {
    let _folder = with_table(STAR_TABLE);
    let dir = tempfile::tempdir().expect("dir");
    let files = STAR_FILES.iter().copied().chain([("workflows/estrela.ts", source)]);
    for (path, text) in files {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(&file, text).expect("write");
    }
    let resources = Resources::new(Some(dir.path().to_path_buf()), None, Arc::new(content::builtin_text));
    let heard = Heard::default();
    let loaded = tracing::subscriber::with_default(heard.clone(), || Script::load(&resources, name));
    let script = loaded.expect("the workflow loads through the bridge");
    let described = script.described["workflows"][0].clone();
    let steps = described["steps"].as_array().cloned().unwrap_or_default();
    let kinds = steps.iter().filter_map(|step| step["step"].as_str()).map(str::to_owned).collect();
    let lines = heard.0.lock().expect("lock").clone();
    (kinds, lines, described)
}

fn warned_build(lines: &[String]) -> bool {
    lines.iter().any(|line| line.contains("leave this module soon") && line.contains("build"))
}

#[test]
fn a_namespace_import_of_a_module_whose_names_moved_still_sees_them_and_is_warned() {
    let source = "import { workflow } from \"sdk\";\nimport * as steps from \"sdk/steps\";\nexport default workflow({ name: \"estrela\", steps: [steps.draft({ agent: \"drafter\" }), steps.build()] });\n";
    let (kinds, lines, _) = star_kinds("estrela", source);
    assert_eq!(kinds, ["draft", "build"]);
    assert!(warned_build(&lines), "{lines:?}");
}

#[test]
fn a_default_and_a_namespace_import_together_keep_the_default_and_see_the_moved_names() {
    let source = "import { workflow } from \"sdk\";\nimport label, * as old from \"../lib/old.js\";\nconst name = label === \"rotulado\" && old.kept === 1 ? \"estrela\" : \"errado\";\nexport default workflow({ name, steps: [old.build()] });\n";
    let (kinds, lines, described) = star_kinds("estrela", source);
    assert_eq!(kinds, ["build"]);
    assert_eq!(described["name"], "estrela", "{described}");
    assert!(warned_build(&lines), "{lines:?}");
}

#[test]
fn a_module_that_reexports_a_module_whose_names_moved_passes_them_on() {
    let source = "import { workflow } from \"sdk\";\nimport * as all from \"../lib/all.ts\";\nimport { made, draft } from \"../lib/some.ts\";\nconst name = made === all.build ? \"estrela\" : \"errado\";\nexport default workflow({ name, steps: [draft({ agent: \"drafter\" }), all.build(), all.deliver()] });\n";
    let (kinds, lines, described) = star_kinds("estrela", source);
    assert_eq!(kinds, ["draft", "build", "deliver"]);
    assert_eq!(described["name"], "estrela", "{described}");
    assert!(warned_build(&lines), "{lines:?}");
}

#[test]
fn a_namespace_import_with_no_moved_names_and_a_named_import_without_them_are_left_alone() {
    let source = "import * as sdk from \"../lib/none.ts\";\nimport { deliver } from \"sdk/steps\";\nexport default sdk.workflow({ name: \"estrela\", steps: [deliver()] });\n";
    let (kinds, lines, _) = star_kinds("estrela", source);
    assert_eq!(kinds, ["deliver"]);
    assert!(!lines.iter().any(|line| line.contains("leave this module soon")), "{lines:?}");
}
