use serde_json::{Value, json};

use super::{drive, of_kind, source};

const PATH: &str = "workflows/counted.ts";

const COUNTED: &str = r#"
import { workflow } from "sdk";
import { wait, act, verify, review, deliver } from "workflows/steps/general.js";

type Entry = { owner: string; total: number };

const held = (ctx): { entry: Entry; record: Entry } => ctx.output("documents").result;

export default workflow({
  name: "conferencia",
  steps: [
    wait({ id: "hold", onReturn: true, human: "Corrija o registro.", continueLabel: "Conferir de novo" }),
    act({
      id: "documents",
      run: async (item, ctx) => {
        const entry: Entry = await ctx.call("books", "entry", { entry: item.title });
        return { entry, record: await ctx.call("books", "record", { entry: item.title }) };
      },
    }),
    verify({
      id: "match",
      criterion: [
        { name: "Mesmo dono", check: (_item, ctx) => ({ met: held(ctx).entry.owner === held(ctx).record.owner, reason: "" }) },
        { name: "Total", check: (_item, ctx) => ({ met: held(ctx).entry.total === held(ctx).record.total, reason: "" }) },
      ],
      onFail: "hold",
      retries: 2,
    }),
    review({ id: "approval", of: "match", onChanges: "hold" }),
    act({ id: "keep", capability: "books", action: "keep", args: (item) => ({ entry: item.title }) }),
    deliver({ capability: "books", action: "settle", args: (item) => ({ entry: item.title }) }),
  ],
});
"#;

fn counted() -> String {
    let plain = script::typescript::plain(PATH, COUNTED).expect("it compiles");
    source(PATH, &plain)
}

fn item() -> Value {
    json!({ "id": "e7", "workflow": "conferencia", "title": "7", "labels": [], "branch": null, "issue": null, "input": null })
}

struct Books {
    records: Vec<f64>,
    read: usize,
}

impl Books {
    fn reply(&mut self, command: &Value) -> Option<Value> {
        let args = &command["args"];
        match command["kind"].as_str()? {
            "call" => Some(match args["action"].as_str()? {
                "entry" => json!({ "owner": "ana", "total": 10.0 }),
                "record" => {
                    self.read += 1;
                    let total = self.records[(self.read - 1).min(self.records.len() - 1)];
                    json!({ "owner": "ana", "total": total })
                }
                "keep" | "settle" => json!({ "entry": args["args"]["entry"], "status": "done" }),
                _ => json!({}),
            }),
            "wait.human" => {
                let buttons: Vec<Value> = args["view"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|block| block["buttons"].as_array().cloned().unwrap_or_default())
                    .collect();
                let action =
                    if buttons.iter().any(|button| button["id"] == "continue") { "continue" } else { "approve" };
                Some(json!({ "action": action, "values": {}, "by": "ana" }))
            }
            _ => Some(Value::Null),
        }
    }
}

fn actions(asked: &[Value]) -> Vec<&str> {
    of_kind(asked, "call").iter().filter_map(|command| command["args"]["action"].as_str()).collect()
}

#[test]
fn what_meets_its_criteria_is_still_approved_by_a_person_before_it_is_delivered() {
    let mut books = Books { records: vec![10.0], read: 0 };
    let (result, asked) = drive(&counted(), &item(), |command| books.reply(command));
    assert_eq!(result["state"], "completed", "{result}");
    assert_eq!(actions(&asked), ["entry", "record", "keep", "settle"]);
    let humans = of_kind(&asked, "wait.human");
    assert_eq!(humans.len(), 1, "green criteria are a floor: a person still approves");
    let shown = humans[0]["args"]["view"].to_string();
    assert!(shown.contains("✓ Total") && shown.contains("✓ Mesmo dono"), "{shown}");
    assert!(of_kind(&asked, "exec").is_empty() && of_kind(&asked, "agent").is_empty(), "no repository check, no agent");
}

#[test]
fn an_unmet_criterion_waits_for_a_fix_and_is_checked_again() {
    let mut books = Books { records: vec![9.0, 10.0], read: 0 };
    let (result, asked) = drive(&counted(), &item(), |command| books.reply(command));
    assert_eq!(result["state"], "completed", "{result}");
    assert_eq!(actions(&asked), ["entry", "record", "entry", "record", "keep", "settle"]);
    let first = of_kind(&asked, "wait.human")[0]["args"]["view"].to_string();
    assert!(first.contains("Conferir de novo"), "{first}");
}

#[test]
fn a_criterion_never_met_stops_after_its_retries_and_asks_a_person() {
    let mut books = Books { records: vec![9.0], read: 0 };
    let mut decided = false;
    let (result, asked) = drive(&counted(), &item(), |command| {
        let view = command["args"]["view"].to_string();
        if command["kind"] == "wait.human" && view.contains("\"cancel\"") {
            decided = true;
            return Some(json!({ "action": "cancel", "values": {}, "by": "ana" }));
        }
        books.reply(command)
    });
    assert!(decided, "the retries ran out and a person decides");
    assert_eq!(result["state"], "cancelled", "{result}");
    assert_eq!(actions(&asked).iter().filter(|action| **action == "record").count(), 3, "first try and two retries");
    assert!(!actions(&asked).contains(&"settle"));
}
