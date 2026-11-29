use std::path::Path;

use serde_json::json;

use crate::hooks::{HookEvent, Hooks};
use crate::tools::script_tool::parse_source;
use crate::tools::{Tool, Workspace};

fn placed(folder: &Path, path: &str, text: &str) -> String {
    let file = folder.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, text).expect("write");
    file.display().to_string()
}

const TABLE: &str = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;

fn content_folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("folder");
    placed(folder.path(), content::retired::TABLE, TABLE);
    placed(folder.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
    placed(folder.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    folder
}

fn tool(import: &str, uses: &str) -> String {
    format!(
        "{import}\nexport const spec = {{ name: \"Slug\", description: {uses}, access: \"read\" }};\nexport function execute(input) {{ return {uses} + \":\" + input.title; }}\n"
    )
}

fn ran(file: &str, source: &str) -> (String, String) {
    let tool = parse_source(Path::new(file), source.to_owned(), true).expect("parsed");
    let dir = Path::new(file).parent().expect("dir");
    let outcome = Tool::run(&tool, &json!({ "title": "x" }), &Workspace::new(dir));
    assert!(!outcome.is_error, "{}", outcome.content);
    (tool.spec.description, outcome.content)
}

#[test]
fn a_script_tool_imports_a_helper_of_the_sdk_and_one_of_its_own() {
    let dir = tempfile::tempdir().expect("dir");
    placed(dir.path(), "lib/twice.ts", "export const twice = (text: string): string => text + text;\n");
    let source = tool(
        "import { slugOf } from \"sdk/flow.js\";\nimport { twice } from \"../lib/twice\";",
        "twice(slugOf(\"Olá Mundo\"))",
    );
    let file = placed(dir.path(), "tools/slug.ts", &source);
    let (described, answer) = ran(&file, &source);
    assert_eq!(described, "ola-mundoola-mundo");
    assert_eq!(answer, "ola-mundoola-mundo:x");
}

#[test]
fn a_script_tool_importing_a_retired_path_is_redirected_and_a_moved_name_bridged() {
    let _folder = content_folder();
    let dir = tempfile::tempdir().expect("dir");
    let retired = tool("import { slugOf } from \"sdk/old/flow\";", "slugOf(\"Olá Mundo\")");
    let file = placed(dir.path(), "retired.ts", &retired);
    assert_eq!(ran(&file, &retired), ("ola-mundo".to_owned(), "ola-mundo:x".to_owned()));
    let moved = tool("import { moved, kept } from \"sdk/zz/old.js\";", "moved + kept");
    let file = placed(dir.path(), "moved.ts", &moved);
    assert_eq!(ran(&file, &moved), ("movedkept".to_owned(), "movedkept:x".to_owned()));
}

const AGENT: &str = r#"import { slugOf } from "sdk/flow.js";
import { guard } from "./guard";
export const spec = { name: slugOf("Guarda Costas") };
export const hooks = { PreToolUse: [{ matcher: "Bash", run: guard }] };
export default `Você é ${slugOf("Guarda Costas")}.`;
"#;

#[test]
fn an_agent_file_imports_the_sdk_and_its_own_hook_and_the_hook_runs_with_them() {
    let dir = tempfile::tempdir().expect("dir");
    placed(
        dir.path(),
        "agents/guard.ts",
        "import { slugOf } from \"sdk/flow.js\";\nexport const guard = (input: any) => ({ decision: \"block\", reason: slugOf(input.tool_input.command) });\n",
    );
    let file = placed(dir.path(), "agents/guarded.ts", AGENT);
    let text = crate::tools::agent_file::markdown(&file, AGENT, &file).expect("markdown");
    let (front, body) = crate::prompt::markdown::frontmatter(&text).expect("header");
    assert_eq!((front["name"].as_str(), body), (Some("guarda-costas"), "Você é guarda-costas."));
    let config = crate::tools::subagent_config::AgentConfig::parse(&front).expect("config");
    let input = json!({ "tool_name": "Bash", "tool_input": { "command": "Rm Tudo" } });
    let workspace = Workspace::new(dir.path());
    let blocked = config.hooks.run(HookEvent::PreToolUse, "Bash", input, &workspace).expect("ran").blocked;
    assert_eq!(blocked.as_deref(), Some("rm-tudo"));
}

#[test]
fn an_agent_file_importing_a_retired_path_and_a_moved_name_reads_through_both() {
    let _folder = content_folder();
    let dir = tempfile::tempdir().expect("dir");
    let source = "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";\nexport const spec = { name: slugOf(\"A B\") };\nexport default moved + kept;\n";
    let file = placed(dir.path(), "agent.ts", source);
    let text = crate::tools::agent_file::markdown(&file, source, &file).expect("markdown");
    let (front, body) = crate::prompt::markdown::frontmatter(&text).expect("header");
    assert_eq!((front["name"].as_str(), body), (Some("a-b"), "movedkept"));
}

fn hook(import: &str, reason: &str) -> String {
    format!(
        "{import}\nexport const event = \"PreToolUse\";\nexport const matcher = \"Bash\";\nexport default (input) => ({{ decision: \"block\", reason: {reason} }});\n"
    )
}

fn blocked(dir: &Path) -> Option<String> {
    let hooks = Hooks::from_scripts(&dir.join("hooks"));
    let workspace = Workspace::new(dir);
    let input = json!({ "tool_name": "Bash", "tool_input": { "command": "Rm Tudo" } });
    hooks.run(HookEvent::PreToolUse, "Bash", input, &workspace).expect("ran").blocked
}

#[test]
fn a_hook_script_imports_a_helper_of_the_sdk_and_one_of_its_own() {
    let dir = tempfile::tempdir().expect("dir");
    placed(dir.path(), "lib/loud.js", "export const loud = (text) => text.toUpperCase();\n");
    let source = hook(
        "import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"../lib/loud.js\";",
        "loud(slugOf(input.tool_input.command))",
    );
    placed(dir.path(), "hooks/guard.js", &source);
    assert_eq!(blocked(dir.path()).as_deref(), Some("RM-TUDO"));
}

#[test]
fn a_hook_script_importing_a_retired_path_and_a_moved_name_runs_through_both() {
    let _folder = content_folder();
    let dir = tempfile::tempdir().expect("dir");
    let source = hook(
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";",
        "slugOf(input.tool_input.command) + moved + kept",
    );
    placed(dir.path(), "hooks/guard.js", &source);
    assert_eq!(blocked(dir.path()).as_deref(), Some("rm-tudomovedkept"));
}

fn skill(import: &str, said: &str) -> String {
    format!("{import}\nexport const description = {said};\nexport default (args) => {said} + \":\" + args;\n")
}

fn skill_said(file: &str) -> (String, String) {
    let path = Path::new(file);
    let described = super::super::skill_script::describe(path).expect("described").description;
    let granted = super::super::skill_script::Granted {
        access: crate::tools::script_tool::ScriptAccess::default(),
        origin: crate::tools::script_tool::Origin::Owner,
        starter: crate::tools::Starter::default(),
    };
    let dir = path.parent().expect("dir");
    let rendered = super::super::skill_script::render(path, "x", dir, &granted).expect("rendered");
    (described, rendered)
}

#[test]
fn a_skill_script_imports_a_helper_of_the_sdk_and_one_of_its_own() {
    let dir = tempfile::tempdir().expect("dir");
    placed(dir.path(), "skills/zz/lib.js", "export const loud = (text) => text.toUpperCase();\n");
    let source = skill(
        "import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"./lib.js\";",
        "loud(slugOf(\"Olá Mundo\"))",
    );
    let file = placed(dir.path(), "skills/zz/run.js", &source);
    assert_eq!(skill_said(&file), ("OLA-MUNDO".to_owned(), "OLA-MUNDO:x".to_owned()));
}

#[test]
fn a_skill_script_importing_a_retired_path_and_a_moved_name_runs_through_both() {
    let _folder = content_folder();
    let dir = tempfile::tempdir().expect("dir");
    let source = skill(
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";",
        "slugOf(\"A B\") + moved + kept",
    );
    let file = placed(dir.path(), "run.js", &source);
    assert_eq!(skill_said(&file), ("a-bmovedkept".to_owned(), "a-bmovedkept:x".to_owned()));
}

fn classified(path: &str, source: &str) -> Option<String> {
    let levels = crate::labels::levels_of(
        "export const labels = { mode: \"enforce\", levels: [\"public\", \"internal\", \"confidential\"] };",
    );
    let classifier = crate::labels::Classifier { path: path.to_owned(), source: source.to_owned() };
    let read = domain::label::Read::new("Notes", domain::label::Trust::System, Some("public".into()));
    crate::labels::classified_by(&[classifier], &levels, read, &json!({ "body": "x" })).label
}

fn classifier(import: &str, label: &str) -> String {
    format!("{import}\nexport const mode = \"enforce\";\nexport function classify(read) {{ return {{ label: {label} }}; }}\n")
}

#[test]
fn a_classifier_imports_a_helper_of_the_sdk_and_one_of_its_own() {
    let folder = tempfile::tempdir().expect("folder");
    placed(folder.path(), "safety/classifiers/lib/level.ts", "export const level = (): string => \"Confidential\";\n");
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let source = classifier(
        "import { slugOf } from \"sdk/flow.js\";\nimport { level } from \"./lib/level\";",
        "slugOf(level())",
    );
    assert_eq!(classified("safety/classifiers/zz.ts", &source).as_deref(), Some("confidential"));
}

#[test]
fn a_classifier_importing_a_retired_path_and_a_moved_name_runs_through_both() {
    let _folder = content_folder();
    let source = classifier(
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";",
        "moved === \"moved\" && kept === \"kept\" ? slugOf(\"Confidential\") : \"public\"",
    );
    assert_eq!(classified("safety/classifiers/zz.ts", &source).as_deref(), Some("confidential"));
}
