use std::path::Path;
use std::sync::Arc;

use crate::bundle::bundle;
use crate::resources::Resources;

fn placed(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

struct Layered {
    repo: tempfile::TempDir,
    user: tempfile::TempDir,
}

impl Layered {
    fn new() -> Layered {
        Layered { repo: tempfile::tempdir().expect("repo"), user: tempfile::tempdir().expect("user") }
    }

    fn resources(&self) -> Resources {
        let builtin: crate::resources::Builtin = Arc::new(content::builtin_text);
        Resources::new(Some(self.repo.path().to_path_buf()), Some(self.user.path().to_path_buf()), builtin)
    }
}

fn front(resources: &Resources, name: &str) -> (serde_json::Value, String) {
    let found = resources.agent(name).expect("the agent loads");
    let header = agent_engine::tools::agent_file::header(&found.text);
    let body = found.text.rsplit("\n---\n").next().unwrap_or_default().to_owned();
    (header, body)
}

#[test]
fn an_agent_of_a_resource_layer_imports_the_sdk_and_a_helper_of_another_layer() {
    let layers = Layered::new();
    placed(
        layers.user.path(),
        "agents/lib/naming.ts",
        "export const loud = (text: string): string => text.toUpperCase();\n",
    );
    placed(
        layers.repo.path(),
        "agents/zz.ts",
        "import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"./lib/naming\";\nexport const spec = { name: slugOf(\"Guarda Costas\") };\nexport default loud(slugOf(\"Olá Mundo\"));\n",
    );
    let (header, body) = front(&layers.resources(), "zz");
    assert_eq!((header["name"].as_str(), body.as_str()), (Some("guarda-costas"), "OLA-MUNDO"));
    placed(layers.repo.path(), "agents/lib/naming.ts", "export const loud = (text: string): string => text + \"!\";\n");
    let (_, body) = front(&layers.resources(), "zz");
    assert_eq!(body, "ola-mundo!", "a helper put in a higher layer is read at once");
}

#[test]
fn an_agent_of_a_resource_layer_importing_a_retired_path_and_a_moved_name_reads_through_both() {
    let table = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;
    let _folder = super::retired::with_table(table);
    let layers = Layered::new();
    placed(layers.user.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
    placed(layers.user.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
    placed(
        layers.repo.path(),
        "agents/zz.ts",
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";\nexport const spec = { name: slugOf(\"A B\") };\nexport default moved + kept;\n",
    );
    let (header, body) = front(&layers.resources(), "zz");
    assert_eq!((header["name"].as_str(), body.as_str()), (Some("a-b"), "movedkept"));
}

#[test]
fn the_bundle_is_kept_until_a_file_it_read_changes_or_one_appears_in_a_higher_layer() {
    let layers = Layered::new();
    let workflow = "import { workflow } from \"sdk\";\nimport { named } from \"./lib/name\";\nexport default workflow({ name: named, steps: [] });\n";
    placed(layers.repo.path(), "workflows/zz.ts", workflow);
    placed(layers.user.path(), "workflows/lib/name.ts", "export const named = \"one\";\n");
    let first = bundle(&layers.resources(), "workflows/zz.ts").expect("bundle");
    assert_eq!(bundle(&layers.resources(), "workflows/zz.ts").expect("again"), first);
    let named = |bundle: &crate::bundle::Bundle| {
        bundle.modules.iter().find(|(path, _)| path == "workflows/lib/name.ts").map(|(_, code)| code.clone())
    };
    assert!(named(&first).is_some_and(|code| code.contains("one")));
    placed(layers.user.path(), "workflows/lib/name.ts", "export const named = \"two\";\n");
    let changed = bundle(&layers.resources(), "workflows/zz.ts").expect("changed");
    assert!(named(&changed).is_some_and(|code| code.contains("two")), "a changed file is read again");
    placed(layers.repo.path(), "workflows/lib/name.ts", "export const named = \"three\";\n");
    let shadowed = bundle(&layers.resources(), "workflows/zz.ts").expect("shadowed");
    assert!(named(&shadowed).is_some_and(|code| code.contains("three")), "a file in a higher layer wins at once");
}

fn listed(imports: &[(&str, &str)], exports: &str) -> String {
    let imports: Vec<String> =
        imports.iter().map(|(from, to)| format!(r#"{{ "from": "{from}", "to": "{to}" }}"#)).collect();
    format!(r#"{{ "schema_version": 1, "imports": [{}], "exports": [{exports}] }}"#, imports.join(","))
}

#[test]
fn a_resource_layer_declares_its_own_redirects_and_the_higher_layer_wins() {
    let layers = Layered::new();
    let user = listed(&[("workflows/lib/old.ts", "workflows/lib/user.ts")], "");
    let moved = r#"{ "from": "workflows/lib/kit.ts", "to": "workflows/lib/pkg.ts", "names": ["moved"] }"#;
    let repo =
        listed(&[("workflows/lib/old.ts", "workflows/lib/repo.ts"), ("agents/lib/old.ts", "agents/lib/new.ts")], moved);
    placed(layers.user.path(), content::retired::TABLE, &user);
    placed(layers.repo.path(), content::retired::TABLE, &repo);
    placed(layers.user.path(), "workflows/lib/user.ts", "export const named = \"user\";\n");
    placed(layers.repo.path(), "workflows/lib/repo.ts", "export const named = \"repo\";\n");
    placed(layers.user.path(), "workflows/lib/kit.ts", "export const kept = \"-kept\";\n");
    placed(layers.user.path(), "workflows/lib/pkg.ts", "export const moved = \"-moved\";\n");
    placed(
        layers.repo.path(),
        "workflows/zz.ts",
        "import { workflow } from \"sdk\";\nimport { named } from \"./lib/old\";\nimport { moved, kept } from \"./lib/kit\";\nexport default workflow({ name: named + moved + kept, steps: [] });\n",
    );
    let script = crate::activation::Script::load(&layers.resources(), "zz").expect("the workflow loads");
    assert_eq!(script.target["workflow"], "repo-moved-kept");
    placed(layers.user.path(), "agents/lib/new.ts", "export const said = \"novo\";\n");
    placed(
        layers.repo.path(),
        "agents/zz.ts",
        "import { said } from \"./lib/old\";\nexport const spec = { name: \"zz\" };\nexport default said;\n",
    );
    let (_, body) = front(&layers.resources(), "zz");
    assert_eq!(body, "novo", "an agent reads the redirects of the resource layers too");
}

const GUARDED: &str = r#"import { refused } from "./lib/guard";
export const spec = { name: "zz" };
export const hooks = { PreToolUse: [{ matcher: "Bash", run: (input: any) => refused(input.tool_input.command) }] };
export const intercept = { tool: [{ matcher: "Read", run: (input: any, ctx: any, next: any) => next(input) }] };
export default "Guarda.";
"#;

#[test]
fn an_agent_s_hooks_and_interceptors_import_through_the_layers_of_the_agent() {
    let layers = Layered::new();
    placed(
        layers.user.path(),
        "agents/lib/guard.ts",
        "export const refused = (command: string) => command.includes(\"rm\") ? { decision: \"block\", reason: \"camada\" } : null;\n",
    );
    placed(layers.repo.path(), "agents/zz.ts", GUARDED);
    let (header, _) = front(&layers.resources(), "zz");
    let config = agent_engine::tools::subagent_config::AgentConfig::parse(&header).expect("config");
    let workspace = agent_engine::tools::Workspace::new(layers.repo.path());
    let input = |command: &str| serde_json::json!({ "tool_name": "Bash", "tool_input": { "command": command } });
    let pre = agent_engine::hooks::HookEvent::PreToolUse;
    let blocked = config.hooks.run(pre, "Bash", input("rm -rf x"), &workspace).expect("ran");
    assert_eq!(blocked.blocked.as_deref(), Some("camada"), "the helper of the other layer is read");
    assert_eq!(config.hooks.run(pre, "Bash", input("ls"), &workspace).expect("ran").blocked, None);
    let run = &config.intercept.tool[0].run;
    let (file, _) = run.rsplit_once('#').expect("an export");
    assert_eq!(content::unscoped(file), layers.repo.path().join("agents/zz.ts").display().to_string());
    let (_, modules) = content::scoped_modules(file).expect("scoped").expect("modules");
    assert!(modules.iter().any(|(path, _)| path == "agents/lib/guard.ts"), "{modules:?}");
}

#[test]
fn a_persisted_agent_header_rebuilds_its_layers_from_the_hook_command_alone() {
    let layers = Layered::new();
    let guard = "export const refused = (command: string) => command.includes(\"rm\") ? { decision: \"block\", reason: \"camada\" } : null;\n";
    placed(layers.user.path(), "agents/lib/guard.ts", guard);
    placed(layers.repo.path(), "agents/zz.ts", GUARDED);
    let (header, _) = front(&layers.resources(), "zz");
    let persisted = serde_json::to_string(&header).expect("persisted");
    let run = header["intercept"]["tool"][0]["run"].as_str().map(str::to_owned).expect("run");
    let (file, _) = run.rsplit_once('#').expect("an export");
    let (roots, entry) = content::scope_of(file).expect("a scope");
    let dirs: Vec<std::path::PathBuf> = layers.resources().layer_dirs().map(|(_, dir)| dir.to_path_buf()).collect();
    assert_eq!((roots.0, entry.as_str()), (dirs, "agents/zz.ts"));
    let reread: serde_json::Value = serde_json::from_str(&persisted).expect("reread");
    let config = agent_engine::tools::subagent_config::AgentConfig::parse(&reread).expect("config");
    let workspace = agent_engine::tools::Workspace::new(layers.repo.path());
    let input = serde_json::json!({ "tool_name": "Bash", "tool_input": { "command": "rm -rf x" } });
    let pre = agent_engine::hooks::HookEvent::PreToolUse;
    let blocked = config.hooks.run(pre, "Bash", input.clone(), &workspace).expect("ran");
    assert_eq!(blocked.blocked.as_deref(), Some("camada"));
    placed(layers.user.path(), "agents/lib/guard.ts", &guard.replace("\"camada\"", "\"refeita\""));
    let blocked = config.hooks.run(pre, "Bash", input, &workspace).expect("ran");
    assert_eq!(blocked.blocked.as_deref(), Some("refeita"), "the layers are read again from disk, not kept");
}
