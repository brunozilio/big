use std::hash::Hash;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::modules::{Layered, Source, Walk};

pub const ENTRY: &str = "@entry";
const SDK: &str = "sdk";
const ROUNDS: u64 = 64;
const START: u64 = 1000;

#[derive(Debug)]
pub struct Outcome {
    pub name: String,
    pub result: Value,
    pub journal: Vec<Value>,
}

struct Nothing;

impl script::Host for Nothing {
    fn call(&self, function: &str, _arguments: Value) -> Result<Value, String> {
        Err(format!("the workflow runtime calls nothing on the host, yet it called {function}"))
    }
}

pub fn bundled(source: &dyn Source, scope: &impl Hash, root: &str) -> Result<Vec<(String, String)>, String> {
    let sdk = Walk::new(source).resolve(SDK, SDK, &[])?;
    let mut modules = super::modules_from(source, scope, &[&sdk, root])?;
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    modules.push((ENTRY.to_owned(), format!("import {};\nexport {{ host }} from {};\n", quoted(root), quoted(&sdk))));
    Ok(modules)
}

pub fn load(file: &Path) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let absolute = std::path::absolute(file).map_err(|error| format!("{}: {error}", file.display()))?;
    loaded(super::folder().as_deref(), &absolute.display().to_string(), &text)
}

pub(crate) fn loaded(folder: Option<&Path>, path: &str, text: &str) -> Result<Vec<(String, String)>, String> {
    let entry = super::modules::entry_of(folder, path)?;
    let source = Layered { folder, entry: Some((&entry, text)) };
    bundled(&source, &("workflow run", folder, &entry, text), &entry)
}

fn run_export(modules: &[(String, String)], export: &str, arguments: &[Value]) -> Result<Value, String> {
    let host: Arc<dyn script::Host> = Arc::new(Nothing);
    let stop = Arc::new(AtomicBool::new(false));
    let limit = script::Limit::Busy(script::MOST_BUSY);
    script::run_modules(modules, ENTRY, export, arguments, host, stop, limit)
}

pub fn describe(modules: &[(String, String)]) -> Result<Vec<String>, String> {
    let described = run_export(modules, "host.describe", &[])?;
    Ok(described["workflows"]
        .as_array()
        .map(|list| list.iter().filter_map(|one| one["name"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default())
}

pub fn key(command: &Value) -> String {
    match command["kind"].as_str() {
        Some("call") => format!(
            "{}.{}",
            command["args"]["capability"].as_str().unwrap_or(""),
            command["args"]["action"].as_str().unwrap_or("")
        ),
        other => other.unwrap_or("").to_owned(),
    }
}

fn reply(fixtures: &Value, command: &Value) -> Result<Value, String> {
    let name = key(command);
    fixtures.get(&name).cloned().ok_or_else(|| format!("no fixture for `{name}` in the fixtures file"))
}

fn activation(target: &Value, item: &Value, journal: &[Value]) -> Value {
    json!({ "target": target, "item": item, "journal": journal, "start": START, "seed": item["id"] })
}

pub fn run(modules: &[(String, String)], name: &str, fixtures: &Value, item: &Value) -> Result<Outcome, String> {
    let target = json!({ "workflow": name });
    let mut journal: Vec<Value> = Vec::new();
    for round in 0..ROUNDS {
        let result = run_export(modules, "host.activate", &[activation(&target, item, &journal)])?;
        if result["state"] != "running" {
            return Ok(Outcome { name: name.to_owned(), result, journal });
        }
        let pending = result["pending"].as_array().cloned().unwrap_or_default();
        for command in pending.iter().rev() {
            let answer = reply(fixtures, command)?;
            journal.push(
                json!({ "seq": command["seq"], "kind": command["kind"], "ok": answer, "at": START + 1000 + round }),
            );
        }
    }
    Err("the workflow did not end within the fixture replies".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKFLOW: &str = r#"import { workflow, on } from "@PACKAGE@";

workflow({
  name: "plan",
  triggers: [on("tracker.issue.created")],
  async run(ctx, item) {
    const plan = await ctx.agent("planner", `planeje ${item.title}`);
    return { plan: plan.text };
  },
});
"#;

    fn item() -> Value {
        json!({ "id": "i1", "title": "x" })
    }

    fn placed(dir: &Path, path: &str, text: &str) -> String {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(&file, text).expect("write");
        file.display().to_string()
    }

    fn plain() -> Vec<(String, String)> {
        let dir = tempfile::tempdir().expect("dir");
        let text = WORKFLOW.replace("@PACKAGE@", &super::super::package());
        let file = placed(dir.path(), "workflows/plan.js", &text);
        loaded(None, &file, &text).expect("modules")
    }

    #[test]
    fn a_workflow_runs_on_the_fixture_replies_and_ends() {
        let fixtures = json!({ "agent": { "text": "o plano" } });
        let outcome = run(&plain(), "plan", &fixtures, &item()).expect("run");
        assert_eq!(outcome.result["state"], "completed");
        assert_eq!(outcome.result["result"]["plan"], "o plano");
        assert_eq!(outcome.journal.len(), 1);
    }

    #[test]
    fn a_missing_fixture_is_named_instead_of_guessed() {
        let error = run(&plain(), "plan", &json!({}), &item()).expect_err("missing");
        assert!(error.contains("no fixture for `agent`"), "{error}");
    }

    #[test]
    fn the_registered_workflow_names_are_described() {
        assert_eq!(describe(&plain()).expect("describe"), vec!["plan".to_owned()]);
    }

    #[test]
    fn a_workflow_reads_a_helper_an_sdk_module_a_retired_path_and_a_moved_name() {
        let folder = tempfile::tempdir().expect("folder");
        let table = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;
        placed(folder.path(), super::super::retired::TABLE, table);
        placed(folder.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
        placed(folder.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
        assert_eq!(super::super::use_folder(folder.path().to_path_buf()), Ok(()));
        let dir = tempfile::tempdir().expect("dir");
        placed(dir.path(), "lib/name.ts", "export const named = (text: string): string => `${text}!`;\n");
        let text = r#"import { workflow } from "sdk";
import { slugOf } from "sdk/old/flow";
import { moved, kept } from "sdk/zz/old.js";
import { named } from "../lib/name";

workflow({
  name: "zz",
  async run(ctx, item) {
    const said = await ctx.agent("planner", item.title);
    return { slug: slugOf("Olá Mundo"), named: named(said.text), both: moved + kept };
  },
});
"#;
        let file = placed(dir.path(), "workflows/zz.ts", text);
        let modules = loaded(Some(folder.path()), &file, text).expect("modules");
        let fixtures = json!({ "agent": { "text": "feito" } });
        let outcome = run(&modules, "zz", &fixtures, &item()).expect("run");
        assert_eq!(outcome.result["state"], "completed", "{:?}", outcome.result);
        let result = &outcome.result["result"];
        assert_eq!((result["slug"].as_str(), result["named"].as_str()), (Some("ola-mundo"), Some("feito!")));
        assert_eq!(result["both"], "movedkept");
    }

    #[test]
    fn the_sdk_is_named_bare_by_the_package_or_by_a_module_inside_it() {
        let package = super::super::package();
        assert_eq!(super::super::sdk_path("sdk").as_deref(), Some("sdk"));
        assert_eq!(super::super::sdk_path(&package).as_deref(), Some("sdk"));
        assert_eq!(super::super::sdk_path(&format!("{package}/flow.js")).as_deref(), Some("sdk/flow.js"));
        assert_eq!(super::super::sdk_path("sdk/release/index.js").as_deref(), Some("sdk/release/index.js"));
        assert_eq!(super::super::sdk_path("sdkish"), None);
        assert_eq!(super::super::sdk_path("sdk/"), None);
    }
}
