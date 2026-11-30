use std::sync::Arc;

use crate::activation::Script;
use crate::resources::Resources;

fn repo_with(name: &str, source: &str) -> (tempfile::TempDir, Resources) {
    let repo = tempfile::tempdir().expect("repo");
    let workflows = repo.path().join("workflows");
    std::fs::create_dir_all(&workflows).expect("workflows");
    std::fs::write(workflows.join(format!("{name}.ts")), source).expect("workflow");
    let resources = Resources::new(Some(repo.path().to_path_buf()), None, Arc::new(content::builtin_text));
    (repo, resources)
}

#[test]
fn a_retired_import_is_redirected_to_the_path_the_table_names() {
    let table = r#"{ "schema_version": 1, "imports": [{ "from": "config.ts", "to": "kit/release.ts" }] }"#;
    let _folder = super::retired::with_table(table);
    let source = "import { workflow } from \"sdk\";\nimport config from \"../config.ts\";\nexport default workflow({ schema_version: 1, name: \"legacy\", statuses: [config.labels.title] });\n";
    let (repo, resources) = repo_with("legacy", source);
    write(&repo, "kit/release.ts", "export default { labels: { title: \"Pacote\" } };\n");
    let script = Script::load(&resources, "legacy").expect("the old import resolves");
    let shape = &script.described["workflows"][0];
    assert_eq!(shape["statuses"][0], "Pacote");
    assert_eq!(shape["schema_version"], 1);
}

fn write(repo: &tempfile::TempDir, path: &str, text: &str) {
    let file = repo.path().join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

#[test]
fn a_workflow_without_a_version_is_migrated_and_a_newer_one_is_refused() {
    let plain = "import { workflow, on } from \"sdk\";\nexport default workflow({ name: \"old\", triggers: [on(\"x.happened\")] });\n";
    let (_repo, resources) = repo_with("old", plain);
    let script = Script::load(&resources, "old").expect("migrated");
    let shape = &script.described["workflows"][0];
    assert_eq!(shape["schema_version"], content::schema::Contract::Workflow.current());
    assert_eq!(shape["triggers"][0]["schema_version"], content::schema::Contract::Trigger.current());
    let newer = "import { workflow } from \"sdk\";\nexport default workflow({ schema_version: 99, name: \"new\" });\n";
    let (_repo, resources) = repo_with("new", newer);
    let refused = Script::load(&resources, "new").err().unwrap_or_default();
    assert!(refused.contains("schema_version 99"), "{refused}");
}

#[test]
fn step_options_that_declare_a_version_are_read_as_versioned_options_and_a_newer_one_is_refused() {
    let source = "import { workflow, step } from \"sdk\";\nconst gather = step({ name: \"gather\", async run(ctx) { return ctx.pass(); } });\nexport default workflow({ schema_version: 1, name: \"gathers\", steps: [gather({ schema_version: 0, label: \"x\" }), gather({ id: \"plain\" })] });\n";
    let (_repo, resources) = repo_with("gathers", source);
    let script = Script::load(&resources, "gathers").expect("gathers");
    let steps = &script.described["workflows"][0]["steps"];
    assert_eq!(steps[0]["options"]["schema_version"], content::schema::Contract::Options.current());
    assert!(steps[1]["options"].get("schema_version").is_none(), "options without a version are left as they are");
    let newer = source.replace("schema_version: 0, label", "schema_version: 99, label");
    let (_repo, resources) = repo_with("gathers", &newer);
    let refused = Script::load(&resources, "gathers").err().unwrap_or_default();
    assert!(refused.contains("step options") && refused.contains("schema_version 99"), "{refused}");
}

#[test]
fn a_workflow_without_output_inherits_what_its_steps_deliver_and_its_own_output_wins() {
    let inherited = "import { workflow } from \"sdk\";\nimport { open } from \"../kit/steps.js\";\nexport default workflow({ schema_version: 1, name: \"lean\", steps: [open()] });\n";
    let (repo, resources) = repo_with("lean", inherited);
    write(&repo, "kit/steps.js", super::DELIVERING);
    let script = Script::load(&resources, "lean").expect("loads");
    let output = script.output.clone().expect("inherited from the delivering step");
    assert_eq!((output.kind.as_str(), output.via.as_deref()), ("bid", Some("code")));
    assert_eq!(output.done.get("merged"), Some(&serde_json::json!(true)));
    assert_eq!(script.described["workflows"][0]["output"]["kind"], "bid");
    let own = inherited.replace("name: \"lean\",", "name: \"lean\", output: { kind: \"report\", audience: \"me\" },");
    let (repo, resources) = repo_with("lean", &own);
    write(&repo, "kit/steps.js", super::DELIVERING);
    let script = Script::load(&resources, "lean").expect("loads");
    assert_eq!(script.output.map(|output| output.kind), Some("report".to_owned()));
    let plain = "import { workflow, step } from \"sdk\";\nconst only = step({ name: \"only\", async run(ctx) { return ctx.pass(); } });\nexport default workflow({ schema_version: 1, name: \"bare\", steps: [only()] });\n";
    let (_repo, resources) = repo_with("bare", plain);
    assert_eq!(Script::load(&resources, "bare").expect("loads").output, None);
}

#[test]
fn an_output_for_an_audience_that_is_not_me_a_group_or_a_space_is_refused() {
    let source = "import { workflow } from \"sdk\";\nexport default workflow({ schema_version: 1, name: \"opinion\", output: { kind: \"report\", audience: \"everyone\" } });\n";
    let (_repo, resources) = repo_with("opinion", source);
    let refused = Script::load(&resources, "opinion").err().unwrap_or_default();
    assert!(refused.contains("audience"), "{refused}");
    let fine = source.replace("everyone", "group:legal");
    let (_repo, resources) = repo_with("opinion", &fine);
    let script = Script::load(&resources, "opinion").expect("loads");
    assert_eq!(script.output.map(|output| output.audience), Some(domain::workflow::Audience::Group("legal".into())));
}
