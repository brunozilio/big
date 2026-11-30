use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::modules::{Layered, Source, Walk};

pub const ENTRY: &str = "@entry";
const SDK: &str = "sdk";
const ROUNDS: u64 = 256;
const START: u64 = 1000;

#[derive(Debug)]
pub struct Outcome {
    pub name: String,
    pub result: Value,
    pub journal: Vec<Value>,
    pub answered: Vec<String>,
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

pub fn replies(fixtures: &Value) -> &Value {
    fixtures.get("replies").filter(|replies| replies.is_object()).unwrap_or(fixtures)
}

pub fn declared_workflow(fixtures: &Value) -> Option<String> {
    fixtures.get("replies").and(fixtures["workflow"].as_str()).map(str::to_owned)
}

pub fn declared_item(fixtures: &Value) -> Option<Value> {
    fixtures.get("replies").and(fixtures.get("item")).cloned()
}

fn rounds(fixtures: &Value) -> u64 {
    fixtures.get("replies").and(fixtures["rounds"].as_u64()).unwrap_or(ROUNDS)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Ok(Value),
    Failed(Value),
    Held,
}

#[derive(Debug)]
pub struct Replies<'a> {
    map: &'a Value,
    used: HashMap<String, usize>,
}

fn spec(value: &Value) -> bool {
    value.as_object().is_some_and(|object| !object.is_empty() && object.keys().all(|key| key.starts_with('$')))
}

pub fn matches(pattern: &Value, actual: &Value) -> bool {
    match (pattern, actual) {
        (Value::Object(wanted), Value::Object(given)) => {
            wanted.iter().all(|(key, value)| given.get(key).is_some_and(|found| matches(value, found)))
        }
        (Value::Array(wanted), Value::Array(given)) => {
            wanted.iter().all(|value| given.iter().any(|found| matches(value, found)))
        }
        (Value::Number(wanted), Value::Number(given)) => wanted.as_f64() == given.as_f64(),
        _ => pattern == actual,
    }
}

impl<'a> Replies<'a> {
    pub fn new(fixtures: &'a Value) -> Self {
        Replies { map: replies(fixtures), used: HashMap::new() }
    }

    pub fn answer(&mut self, command: &Value) -> Result<Answer, String> {
        let name = key(command);
        let kind = command["kind"].as_str().unwrap_or("");
        let found = [name.as_str(), kind, "*"].into_iter().find_map(|at| self.map.get(at).map(|entry| (at, entry)));
        let (at, entry) = found.ok_or_else(|| format!("no fixture for `{name}` in the fixtures file"))?;
        self.resolve(at.to_owned(), entry, command)
    }

    fn resolve(&mut self, at: String, entry: &Value, command: &Value) -> Result<Answer, String> {
        if !spec(entry) {
            return Ok(Answer::Ok(entry.clone()));
        }
        if let Some(rules) = entry.get("$when") {
            return self.rule(&at, rules, command);
        }
        if let Some(list) = entry.get("$replies") {
            let list = list.as_array().filter(|list| !list.is_empty());
            let list = list.ok_or_else(|| format!("`{at}`: $replies is a non-empty list"))?;
            let used = self.used.entry(at.clone()).or_default();
            let chosen = list.get(*used).or(list.last()).cloned().unwrap_or_default();
            let next = format!("{at}#{used}");
            *used += 1;
            return self.resolve(next, &chosen, command);
        }
        if let Some(reply) = entry.get("$reply") {
            return Ok(Answer::Ok(reply.clone()));
        }
        if let Some(error) = entry.get("$error") {
            let error = match error.as_str() {
                Some(message) => json!({ "kind": "permanent", "message": message }),
                None => error.clone(),
            };
            return Ok(Answer::Failed(error));
        }
        if entry.get("$unanswered").is_some_and(|held| held == true) {
            return Ok(Answer::Held);
        }
        Err(format!("`{at}`: a fixture object of $ keys holds $when, $replies, $reply, $error or $unanswered"))
    }

    fn rule(&mut self, at: &str, rules: &Value, command: &Value) -> Result<Answer, String> {
        let rules = rules.as_array().ok_or_else(|| format!("`{at}`: $when is a list of rules"))?;
        for (index, rule) in rules.iter().enumerate() {
            let mut rest = rule.as_object().cloned().ok_or_else(|| format!("`{at}`: each $when rule is an object"))?;
            let pattern = rest.remove("$match");
            if pattern.is_none_or(|pattern| matches(&pattern, command)) {
                return self.resolve(format!("{at}/{index}"), &Value::Object(rest), command);
            }
        }
        Err(format!("no $when rule of `{at}` matches the command {command}"))
    }
}

fn activation(target: &Value, item: &Value, journal: &[Value]) -> Value {
    json!({ "target": target, "item": item, "journal": journal, "start": START, "seed": item["id"] })
}

fn waiting(pending: &[Value]) -> String {
    let named: Vec<String> = pending.iter().map(|command| format!("{} {}", command["seq"], key(command))).collect();
    named.join(", ")
}

pub fn run(modules: &[(String, String)], name: &str, fixtures: &Value, item: &Value) -> Result<Outcome, String> {
    run_watched(modules, name, fixtures, item, &mut |_, _| {})
}

pub fn run_watched(
    modules: &[(String, String)],
    name: &str,
    fixtures: &Value,
    item: &Value,
    answered_now: &mut dyn FnMut(&Value, &str),
) -> Result<Outcome, String> {
    let target = json!({ "workflow": name });
    let mut journal: Vec<Value> = Vec::new();
    let mut replies = Replies::new(fixtures);
    let mut pending: Vec<Value> = Vec::new();
    let mut answered_keys: Vec<String> = Vec::new();
    let most = rounds(fixtures);
    for round in 0..most {
        let result = run_export(modules, "host.activate", &[activation(&target, item, &journal)])?;
        if result["state"] != "running" {
            return Ok(Outcome { name: name.to_owned(), result, journal, answered: answered_keys });
        }
        pending = result["pending"].as_array().cloned().unwrap_or_default();
        let at = START + 1000 + round;
        let mut answered = false;
        for command in &pending {
            let (seq, kind) = (&command["seq"], &command["kind"]);
            let entry = match replies.answer(command)? {
                Answer::Ok(value) => json!({ "seq": seq, "kind": kind, "ok": value, "at": at }),
                Answer::Failed(error) => json!({ "seq": seq, "kind": kind, "error": error, "at": at }),
                Answer::Held => continue,
            };
            answered_now(&entry, &key(command));
            journal.push(entry);
            answered_keys.push(key(command));
            answered = true;
        }
        if !answered {
            return Err(format!("the workflow waits on {} and the fixtures answer none of them", waiting(&pending)));
        }
    }
    Err(format!(
        "the workflow did not end within {most} rounds of fixture replies; it still waits on {}",
        waiting(&pending)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKFLOW: &str = r#"import { workflow, on } from "@PACKAGE@";

workflow({
  name: "plan",
  triggers: [on("desk.issue.created")],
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
    fn each_answer_is_told_as_it_is_given() {
        let fixtures = json!({ "agent": { "text": "o plano" } });
        let mut told = Vec::new();
        let outcome =
            run_watched(&plain(), "plan", &fixtures, &item(), &mut |entry, named| told.push((named.to_owned(), entry["ok"].clone())))
                .expect("run");
        assert_eq!(outcome.result["state"], "completed");
        assert_eq!(told, [("agent".to_owned(), json!({ "text": "o plano" }))]);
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

    const FORMS: &str = r#"import { workflow } from "@PACKAGE@";

workflow({
  name: "zz-forms",
  async run(ctx, item) {
    const first = await ctx.agent("planner", "a");
    const second = await ctx.agent("planner", "b");
    const third = await ctx.agent("planner", "c");
    const other = await ctx.agent("developer", "d");
    let failed = null;
    try {
      await ctx.call("desk", "issue", { issue: item.issue });
    } catch (error) {
      failed = String(error && error.message ? error.message : error);
    }
    const raced = await ctx.race([ctx.event("zz.done", {}), (branch) => branch.waitHuman([])]);
    return { said: [first.text, second.text, third.text, other.text], failed, raced: raced.value.action };
  },
});
"#;

    fn forms() -> Vec<(String, String)> {
        let dir = tempfile::tempdir().expect("dir");
        let text = FORMS.replace("@PACKAGE@", &super::super::package());
        let file = placed(dir.path(), "workflows/zz-forms.js", &text);
        loaded(None, &file, &text).expect("modules")
    }

    fn declared(replies: Value) -> Value {
        json!({ "workflow": "zz-forms", "item": { "id": "i9", "issue": "T-9" }, "rounds": 20, "replies": replies })
    }

    #[test]
    fn fixtures_answer_by_call_order_by_a_matched_command_with_an_error_and_leave_a_wait_open() {
        let fixtures = declared(json!({
            "agent": { "$when": [
                { "$match": { "args": { "name": "planner" } }, "$replies": [{ "text": "um" }, { "text": "dois" }] },
                { "$reply": { "text": "outro" } }
            ] },
            "desk.issue": { "$error": "fora do ar" },
            "event": { "$unanswered": true },
            "*": { "action": "ok", "values": {}, "by": "ana" }
        }));
        assert_eq!(declared_workflow(&fixtures).as_deref(), Some("zz-forms"));
        let item = declared_item(&fixtures).expect("item");
        let outcome = run(&forms(), "zz-forms", &fixtures, &item).expect("run");
        assert_eq!(outcome.result["state"], "completed", "{:?}", outcome.result);
        let result = &outcome.result["result"];
        assert_eq!(result["said"], json!(["um", "dois", "dois", "outro"]), "the last of the replies repeats");
        assert!(result["failed"].as_str().is_some_and(|failed| failed.contains("fora do ar")), "{result}");
        assert_eq!(result["raced"], "ok");
        assert!(outcome.journal.iter().all(|entry| entry["kind"] != "event"), "the event is left unanswered");
    }

    #[test]
    fn a_command_no_rule_matches_and_a_round_with_nothing_answered_are_named() {
        let unmatched =
            declared(json!({ "agent": { "$when": [{ "$match": { "args": { "name": "zz" } }, "$reply": {} }] } }));
        let error = run(&forms(), "zz-forms", &unmatched, &item()).expect_err("unmatched");
        assert!(error.contains("no $when rule of `agent` matches"), "{error}");
        let held = declared(json!({ "*": { "$unanswered": true } }));
        let error = run(&forms(), "zz-forms", &held, &item()).expect_err("held");
        assert!(error.contains("answer none of them") && error.contains("agent"), "{error}");
        let plain = json!({ "agent": { "text": "x" } });
        assert_eq!((declared_workflow(&plain), declared_item(&plain)), (None, None), "a flat file declares nothing");
    }

    #[test]
    fn a_pattern_matches_part_of_an_object_and_any_element_of_a_list() {
        let command = json!({ "kind": "wait.human", "args": { "view": [{ "type": "markdown" }, { "type": "review", "change": "proposal-7" }] } });
        assert!(matches(&json!({ "args": { "view": [{ "type": "review" }] } }), &command));
        assert!(!matches(&json!({ "args": { "view": [{ "type": "merge" }] } }), &command));
        assert!(!matches(&json!({ "step": "review" }), &command), "a missing field does not match");
    }

    #[test]
    fn the_sdk_is_named_bare_by_the_package_or_by_a_module_inside_it() {
        let package = super::super::package();
        assert_eq!(super::super::sdk_path("sdk").as_deref(), Some("sdk"));
        assert_eq!(super::super::sdk_path(&package).as_deref(), Some("sdk"));
        assert_eq!(super::super::sdk_path(&format!("{package}/flow.js")).as_deref(), Some("sdk/flow.js"));
        assert_eq!(super::super::shared_path("sdk/flow.js").as_deref(), Some("sdk/flow.js"));
        assert_eq!(super::super::shared_path("workflows/steps").as_deref(), Some("workflows/steps/index"));
        assert_eq!(super::super::shared_path("workflows/steps/general.js").as_deref(), Some("workflows/steps/general.js"));
        assert_eq!(super::super::shared_path("workflows/stepsish"), None);
        assert_eq!(super::super::shared_path("workflows/steps/"), None);
        assert_eq!(super::super::sdk_path("sdkish"), None);
        assert_eq!(super::super::sdk_path("sdk/"), None);
    }
}
