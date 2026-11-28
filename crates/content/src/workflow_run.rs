use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

const RUNTIME: &str = "sdk/index.js";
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

fn module(workflow: &str) -> Result<String, String> {
    let runtime = super::builtin_text(RUNTIME).ok_or("the workflow runtime is built in")?;
    Ok(format!("{runtime}\n{workflow}"))
}

fn run_export(source: &str, export: &str, arguments: &[Value]) -> Result<Value, String> {
    let host: Arc<dyn script::Host> = Arc::new(Nothing);
    let stop = Arc::new(AtomicBool::new(false));
    script::run("workflow.js", source, export, arguments, &Value::Null, host, stop)
}

pub fn describe(workflow: &str) -> Result<Vec<String>, String> {
    let described = run_export(&module(workflow)?, "host.describe", &[])?;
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

pub fn run(workflow: &str, name: &str, fixtures: &Value, item: &Value) -> Result<Outcome, String> {
    let source = module(workflow)?;
    let target = json!({ "workflow": name });
    let mut journal: Vec<Value> = Vec::new();
    for round in 0..ROUNDS {
        let result = run_export(&source, "host.activate", &[activation(&target, item, &journal)])?;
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

    const WORKFLOW: &str = r#"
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

    #[test]
    fn a_workflow_runs_on_the_fixture_replies_and_ends() {
        let fixtures = json!({ "agent": { "text": "o plano" } });
        let outcome = run(WORKFLOW, "plan", &fixtures, &item()).expect("run");
        assert_eq!(outcome.result["state"], "completed");
        assert_eq!(outcome.result["result"]["plan"], "o plano");
        assert_eq!(outcome.journal.len(), 1);
    }

    #[test]
    fn a_missing_fixture_is_named_instead_of_guessed() {
        let error = run(WORKFLOW, "plan", &json!({}), &item()).expect_err("missing");
        assert!(error.contains("no fixture for `agent`"), "{error}");
    }

    #[test]
    fn the_registered_workflow_names_are_described() {
        assert_eq!(describe(WORKFLOW).expect("describe"), vec!["plan".to_owned()]);
    }
}
