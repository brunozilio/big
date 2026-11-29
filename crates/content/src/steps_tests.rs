use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::bundle::bundle;

struct NoHost;

impl script::Host for NoHost {
    fn call(&self, function: &str, _arguments: Value) -> Result<Value, String> {
        Err(format!("the sdk calls nothing on the host, yet it called {function}"))
    }
}

fn source(path: &str, text: &str) -> String {
    bundle(path, text).unwrap_or_else(|error| panic!("bundle: {error}"))
}

fn call(source: &str, function: &str, arguments: &[Value]) -> Value {
    let host: Arc<dyn script::Host> = Arc::new(NoHost);
    let stop = Arc::new(AtomicBool::new(false));
    script::run("workflow.js", source, function, arguments, &Value::Null, host, stop)
        .unwrap_or_else(|error| panic!("{function}: {error}"))
}

fn drive(source: &str, item: &Value, mut reply: impl FnMut(&Value) -> Option<Value>) -> (Value, Vec<Value>) {
    let mut journal: Vec<Value> = Vec::new();
    let mut asked: Vec<Value> = Vec::new();
    for round in 0..200 {
        let activation = json!({ "item": item, "journal": journal, "start": 1000, "seed": item["id"] });
        let result = call(source, "host.activate", std::slice::from_ref(&activation));
        if result["state"] != "running" {
            assert_eq!(result, call(source, "host.activate", &[activation]), "the same journal replays the same");
            return (result, asked);
        }
        let pending = result["pending"].as_array().expect("pending").clone();
        let mut answered = false;
        for command in &pending {
            if !asked.iter().any(|known| known["seq"] == command["seq"]) {
                asked.push(command.clone());
            }
            let Some(value) = reply(command) else { continue };
            answered = true;
            let entry = match value.get("failed") {
                Some(error) => {
                    json!({ "seq": command["seq"], "kind": command["kind"], "error": error, "at": 2000 + round })
                }
                None => json!({ "seq": command["seq"], "kind": command["kind"], "ok": value, "at": 2000 + round }),
            };
            journal.push(entry);
        }
        assert!(answered, "the fake host answers something each round: {result}");
    }
    panic!("the workflow never ended")
}

fn item(issue: Value) -> Value {
    json!({ "id": "i1", "workflow": "entrega", "title": "x", "labels": [], "branch": null, "issue": issue,
        "input": null, "checks": ["lint", "test"] })
}

fn calls<'a>(asked: &'a [Value], action: &str) -> Vec<&'a Value> {
    asked.iter().filter(|command| command["kind"] == "call" && command["args"]["action"] == action).collect()
}

fn of_kind<'a>(asked: &'a [Value], kind: &str) -> Vec<&'a Value> {
    asked.iter().filter(|command| command["kind"] == kind).collect()
}

#[test]
fn a_script_step_asks_the_host_for_one_effect_and_passes_what_it_returned() {
    let text = r#"
import { workflow } from "sdk";
import { script } from "sdk/steps";
export default workflow({
  name: "so-script",
  steps: [script({ name: "count-matches", input: (ctx) => ({ pattern: ctx.item.title }), pure: true })],
});
"#;
    let (result, asked) = drive(&source("workflows/so-script.ts", text), &item(json!("T-1")), |command| {
        (command["kind"] == "script").then(|| json!({ "total": 4 }))
    });
    let ran = of_kind(&asked, "script");
    assert_eq!(ran.len(), 1, "{asked:?}");
    assert_eq!(ran[0]["args"]["name"], "count-matches");
    assert_eq!(ran[0]["args"]["pure"], true);
    assert!(ran[0]["args"]["input"]["pattern"].is_string(), "{}", ran[0]);
    assert!(of_kind(&asked, "agent").is_empty() && of_kind(&asked, "exec").is_empty());
    assert_eq!(result["state"], "completed", "{result}");
}

fn btw_workflow() -> String {
    let text = super::builtin_text("workflows/btw.ts").expect("the side question workflow is built in");
    source("workflows/btw.ts", &text)
}

#[test]
fn a_side_question_talks_in_the_application_folder_until_the_person_closes_it() {
    let described = call(&btw_workflow(), "host.describe", &[]);
    assert_eq!(described["workflows"][0]["accepts"], json!([]), "only the side question route picks it");
    assert_eq!(described["workflows"][0]["aside"], true, "it declares it answers side questions");
    assert_eq!(described["workflows"][0]["statuses"], json!(["Conversando", "Feito"]));
    let item = json!({ "id": "i9", "workflow": "pergunta", "title": "swagger", "labels": [], "branch": null,
        "description": "o swagger está atualizado?", "input": null });
    let mut waits = 0;
    let (result, asked) = drive(&btw_workflow(), &item, |command| match command["kind"].as_str()? {
        "agent" => Some(json!({ "session": "s9", "text": "sim" })),
        "wait.human" => {
            waits += 1;
            Some(json!({ "action": if waits < 2 { "other" } else { "close" } }))
        }
        "status.set" => Some(Value::Null),
        _ => None,
    });
    assert_eq!(result["state"], "completed", "{result}");
    let ran = of_kind(&asked, "agent");
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0]["args"]["inPlace"], json!(true));
    assert_eq!(ran[0]["args"]["mode"], "plan");
    assert!(ran[0]["args"]["worktree"].is_null(), "no worktree");
    assert_eq!(ran[0]["args"]["input"]["prompt"], "o swagger está atualizado?");
    let statuses: Vec<&Value> =
        of_kind(&asked, "status.set").into_iter().map(|command| &command["args"]["name"]).collect();
    assert_eq!(statuses, [&json!("Conversando"), &json!("Feito")]);
    assert!(of_kind(&asked, "call").is_empty(), "no tracker, no pull request");
}

const ASKING: &str = r#"
import { workflow } from "sdk";
import { ask } from "sdk/steps";
export default workflow({
  name: "so-ask",
  async run(ctx) {
    const done = await ask(ctx, { question: "When is the launch?", context: "Project Atlas", mode: "fast" });
    return { outcome: done.outcome, data: done.data };
  },
});
"#;

#[test]
fn ask_puts_the_question_to_the_assistant_and_keeps_the_answer_and_thread() {
    let answer =
        json!({ "answer": "Friday.", "sources": [{ "title": "Plan", "url": "https://docs/plan" }], "thread": "th-1" });
    let (result, asked) =
        drive(&source("workflows/so-ask.ts", ASKING), &item(Value::Null), |command| match command["kind"].as_str() {
            Some("call") => Some(answer.clone()),
            _ => Some(Value::Null),
        });
    let asks = calls(&asked, "ask");
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0]["args"]["capability"], "assistant");
    assert_eq!(
        asks[0]["args"]["args"],
        json!({ "question": "When is the launch?", "context": "Project Atlas", "mode": "fast" })
    );
    assert_eq!(result["result"]["outcome"], "passed", "{result}");
    assert_eq!(result["result"]["data"]["answer"], "Friday.");
    assert_eq!(result["result"]["data"]["thread"], "th-1");
}

#[test]
fn ask_without_an_assistant_moves_on_and_says_why() {
    let (result, _) = drive(&source("workflows/so-ask.ts", ASKING), &item(Value::Null), |_| Some(Value::Null));
    assert_eq!(result["result"]["outcome"], "skipped", "{result}");
    assert!(result["result"]["data"]["reason"].as_str().is_some_and(|reason| reason.contains("assistant")), "{result}");
}

#[path = "stdlib_generic_tests.rs"]
mod generic;

#[path = "steps_human_tests.rs"]
mod human;

#[path = "stdlib_verify_tests.rs"]
mod verify;
