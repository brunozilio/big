use serde_json::{Value, json};

use super::{drive, of_kind, source};

const ROUTED: &str = r#"
import { workflow, role, admins } from "sdk";
import { approve, askHuman, handoff } from "workflows/steps";

export default workflow({
  name: "compra",
  steps: [
    askHuman({ text: "Qual o centro de custo?", fields: [{ name: "centro", label: "Centro", kind: "text", required: true }], assignTo: role("compras") }),
    approve({ text: (item) => `Aprovar ${item.title}`, assignTo: role("controller") }),
    handoff({ text: "Emitir o pedido", assignTo: admins() }),
  ],
});
"#;

fn item() -> Value {
    json!({ "id": "c1", "workflow": "compra", "title": "Notebook", "labels": [], "branch": null, "issue": null, "input": null })
}

#[derive(Default)]
struct Desk {
    asked: usize,
    rejected: bool,
}

impl Desk {
    fn reply(&mut self, command: &Value) -> Option<Value> {
        if command["kind"] != "wait.human" {
            return Some(Value::Null);
        }
        self.asked += 1;
        Some(match command["step"].as_str()? {
            "request-info" if self.asked == 1 => {
                json!({ "action": "submit", "values": { "centro": " " }, "by": "ana" })
            }
            "request-info" => json!({ "action": "submit", "values": { "centro": "CC-12" }, "by": "ana" }),
            "approve" if self.rejected => json!({ "action": "reject", "values": { "note": "caro" }, "by": "bia" }),
            "approve" => json!({ "action": "approve", "values": { "note": "ok, dentro do teto" }, "by": "bia" }),
            _ => json!({ "action": "done", "values": {}, "by": "root" }),
        })
    }
}

#[test]
fn each_human_step_waits_for_its_assignee_and_keeps_who_answered_and_the_note() {
    let mut desk = Desk::default();
    let (result, asked) = drive(&source("workflows/compra.ts", ROUTED), &item(), |command| desk.reply(command));
    assert_eq!(result["state"], "completed", "{result}");
    let waits = of_kind(&asked, "wait.human");
    let assigned: Vec<&Value> = waits.iter().map(|command| &command["args"]["assignTo"]).collect();
    assert_eq!(
        assigned,
        [
            &json!({ "role": "compras" }),
            &json!({ "role": "compras" }),
            &json!({ "role": "controller" }),
            &json!("admins")
        ]
    );
    assert_eq!(waits[2]["args"]["view"][0]["text"], "Aprovar Notebook");
    let form = &waits[0]["args"]["view"][1];
    assert_eq!(form["type"], "form", "{form}");
    let rendered = result.to_string();
    assert!(rendered.contains("CC-12") && rendered.contains("ok, dentro do teto"), "{rendered}");
}

#[test]
fn a_rejection_fails_the_approval_and_offers_the_usual_way_out() {
    let mut desk = Desk { rejected: true, ..Desk::default() };
    let (result, asked) = drive(&source("workflows/compra.ts", ROUTED), &item(), |command| {
        if command["kind"] == "wait.human" && command["step"].is_null() {
            return Some(json!({ "action": "cancel", "values": {}, "by": "bia" }));
        }
        desk.reply(command)
    });
    assert_eq!(result["state"], "cancelled", "{result}");
    let waits = of_kind(&asked, "wait.human");
    let last = waits.last().map(|command| command["args"]["view"][0]["text"].clone()).unwrap_or_default();
    assert_eq!(last, "**Approval failed.** rejected");
}

#[test]
fn a_wait_without_an_assignee_sends_none() {
    let plain = r#"
import { workflow } from "sdk";
import { approve } from "workflows/steps";
export default workflow({ name: "simples", steps: [approve()] });
"#;
    let mut desk = Desk::default();
    let (result, asked) = drive(&source("workflows/simples.ts", plain), &item(), |command| desk.reply(command));
    assert_eq!(result["state"], "completed", "{result}");
    assert!(of_kind(&asked, "wait.human").iter().all(|command| command["args"].get("assignTo").is_none()));
    assert!(of_kind(&asked, "wait.human").iter().all(|command| command["args"].get("sla").is_none()));
    assert!(of_kind(&asked, "call").is_empty(), "no sla, no calendar");
}

const TIMED: &str = r#"
import { workflow, role } from "sdk";
import { approve, handoff } from "workflows/steps";
export default workflow({
  name: "prazo",
  steps: [
    approve({ assignTo: role("gerente"), sla: "24h", remind: ["4h", "nunca"], escalate: [role("diretor")], onExpire: "fail", calendar: true }),
    handoff({ sla: "2d", onExpire: "pass" }),
  ],
});
"#;

fn timed(command: &Value, expire: &mut bool) -> Value {
    if command["kind"] == "call" {
        return json!({ "holidays": [{ "date": "1970-12-25", "name": "Natal" }], "weekend": [6, 7] });
    }
    if command["step"].is_null() {
        *expire = false;
        return json!({ "action": "retry", "values": {}, "by": "ana" });
    }
    if *expire || command["step"] == "handoff" {
        return json!({ "outcome": "expired", "at": "1970-01-02T00:00:00Z" });
    }
    json!({ "action": "approve", "values": {}, "by": "dani" })
}

#[test]
fn an_sla_sends_the_clock_with_the_holidays_and_an_expired_wait_follows_on_expire() {
    let mut expire = true;
    let (result, asked) =
        drive(&source("workflows/prazo.ts", TIMED), &item(), |command| Some(timed(command, &mut expire)));
    assert_eq!(result["state"], "completed", "{result}");
    let calls = of_kind(&asked, "call");
    let wanted =
        json!({ "capability": "calendar", "action": "holidays", "args": { "from": "1970-01-01", "to": "1971-12-31" } });
    assert_eq!((&calls[0]["args"], &calls[0]["optional"]), (&wanted, &json!(true)));
    assert!(calls.iter().all(|command| command["step"] != "handoff"), "no calendar, no holidays call");
    let waits = of_kind(&asked, "wait.human");
    let sla = json!({
        "within": 86_400_000,
        "remind": [14_400_000],
        "escalate": [{ "role": "diretor" }],
        "calendar": { "holidays": [{ "date": "1970-12-25", "name": "Natal" }], "weekend": [6, 7] },
        "ends": true,
    });
    assert_eq!(waits[0]["args"]["sla"], sla);
    assert_eq!(waits[1]["args"]["view"][0]["text"], "**Approval failed.** expired");
    let handed = waits.iter().find(|command| command["step"] == "handoff").expect("handoff");
    assert_eq!(handed["args"]["sla"], json!({ "within": 172_800_000, "remind": [], "escalate": [], "ends": true }));
    assert!(result.to_string().contains("expired"), "{result}");
}
