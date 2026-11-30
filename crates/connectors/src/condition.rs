use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::descriptor::ActionSpec;

const RESULT: &str = "/result/";
const TO: &str = "to";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub arg: String,
    pub from: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atomic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Replaced {
    pub to: Value,
    pub told: Value,
}

fn found(result: &Value, path: &str) -> Option<Value> {
    let place = json!({ "result": result });
    place.pointer(path).filter(|value| !value.is_null() && value.as_str() != Some("")).cloned()
}

impl Condition {
    pub fn expected(&self, read: &str, result: &Value) -> Option<Value> {
        found(result, self.from.get(read)?)
    }

    pub fn carried(&self, read: (&str, &Value), args: &Value) -> Option<Value> {
        let mut args = args.clone();
        let sent = args.as_object_mut()?;
        if sent.get(&self.arg).is_none_or(Value::is_null) {
            sent.insert(self.arg.clone(), self.expected(read.0, read.1)?);
        }
        Some(args)
    }

    pub fn replaced(&self, answer: &Value) -> Option<Replaced> {
        let told = found(answer, self.replaced.as_deref()?)?;
        let to = told.get(TO).filter(|to| !to.is_null())?.clone();
        Some(Replaced { to, told })
    }
}

fn declares(schema: &Value, field: &str) -> bool {
    schema["properties"].as_object().is_none_or(|fields| fields.contains_key(field))
}

fn head(path: &str) -> Option<&str> {
    path.strip_prefix(RESULT)?.split('/').next()
}

fn said(schema: &Value, path: &str) -> bool {
    head(path).is_some_and(|field| declares(schema, field))
}

pub fn problems(action: &ActionSpec, actions: &[ActionSpec]) -> Vec<String> {
    let Some(condition) = &action.condition else { return Vec::new() };
    let name = &action.name;
    let mut found = Vec::new();
    if !action.writes {
        found.push(format!("{name} declares a condition but does not write"));
    }
    if !declares(&action.input_schema, &condition.arg) {
        found.push(format!("{name} is conditioned by {}, which its input_schema does not declare", condition.arg));
    }
    if condition.from.is_empty() {
        found.push(format!("{name} is conditioned but names no read (from)"));
    }
    for (read, path) in &condition.from {
        match actions.iter().find(|known| &known.name == read) {
            None => found.push(format!("{name} is conditioned by {read}, which the connector does not offer")),
            Some(known) if !said(&known.output_schema, path) => {
                found.push(format!("{name} is conditioned by {path}, which {read} does not declare"));
            }
            Some(_) => {}
        }
    }
    match &condition.replaced {
        Some(path) if !said(&action.output_schema, path) => {
            found.push(format!("{name} says what it replaced at {path}, which it does not declare"));
        }
        None if !condition.atomic => found.push(format!(
            "{name} is conditioned but neither the system refuses it (atomic) nor does it say what it replaced (replaced): an edit made during the write would be lost"
        )),
        _ => {}
    }
    found
}

#[cfg(test)]
mod tests {
    use domain::operation::{Kind, Profile, Reversible, Risk};

    use super::*;
    use crate::descriptor::Idempotency;

    fn condition(declared: Value) -> Condition {
        serde_json::from_value(declared).expect("condition")
    }

    fn profile() -> Profile {
        Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, false, false)
    }

    #[test]
    fn a_write_carries_what_the_read_showed_unless_it_already_says() {
        let known =
            condition(json!({ "arg": "expected", "from": { "desk.ticket": "/result/status" }, "atomic": true }));
        let read = json!({ "status": "Doing" });
        let carried = known.carried(("desk.ticket", &read), &json!({ "id": "T" }));
        assert_eq!(carried, Some(json!({ "id": "T", "expected": "Doing" })));
        let given = known.carried(("desk.ticket", &read), &json!({ "expected": "Open" }));
        assert_eq!(given, Some(json!({ "expected": "Open" })));
        assert_eq!(known.carried(("desk.other", &read), &json!({})), None);
        assert_eq!(known.carried(("desk.ticket", &json!({ "status": "" })), &json!({})), None);
    }

    #[test]
    fn a_write_says_what_it_replaced() {
        let known = condition(json!({ "arg": "e", "from": {}, "replaced": "/result/replaced" }));
        let told = json!({ "to": false, "author": "Ana" });
        let found = known.replaced(&json!({ "replaced": told }));
        assert_eq!(found, Some(Replaced { to: json!(false), told }));
        assert_eq!(known.replaced(&json!({ "replaced": null })), None);
        assert_eq!(known.replaced(&json!({ "replaced": { "author": "Ana" } })), None);
    }

    #[test]
    fn a_wrong_condition_says_what_is_wrong() {
        let output = json!({ "properties": { "status": {} } });
        let read = ActionSpec::read("desk.ticket", json!({}), output.clone(), profile());
        let input = json!({ "properties": { "expected": {} } });
        let with = |declared: Value| {
            let mut write =
                ActionSpec::write("desk.move", input.clone(), output.clone(), Idempotency::Native, profile());
            write.condition = Some(condition(declared));
            problems(&write, &[read.clone(), write.clone()])
        };
        let from = json!({ "desk.ticket": "/result/status" });
        assert!(with(json!({ "arg": "expected", "from": from, "atomic": true })).is_empty());
        assert!(with(json!({ "arg": "expected", "from": from, "replaced": "/result/status" })).is_empty());
        assert!(with(json!({ "arg": "expected", "from": from }))[0].contains("would be lost"));
        assert!(with(json!({ "arg": "seen", "from": from, "atomic": true }))[0].contains("input_schema"));
        assert!(with(json!({ "arg": "expected", "from": {}, "atomic": true }))[0].contains("names no read"));
        let gone = json!({ "desk.gone": "/result/status" });
        assert!(with(json!({ "arg": "expected", "from": gone, "atomic": true }))[0].contains("does not offer"));
        let other = json!({ "desk.ticket": "/result/key" });
        assert!(with(json!({ "arg": "expected", "from": other, "atomic": true }))[0].contains("does not declare"));
        let lost = with(json!({ "arg": "expected", "from": from, "replaced": "/result/lost" }));
        assert!(lost[0].contains("does not declare"));
    }
}
