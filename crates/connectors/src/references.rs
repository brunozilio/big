use domain::workflow::Reference;
use domain::workflow::reference::REFERENCE;
use serde_json::{Value, json};

const FIELDS: [&str; 4] = ["subject", "state", "url", "done"];

fn picked(declared: &Value, place: &Value) -> Value {
    match declared {
        Value::String(pointer) if pointer.starts_with('/') => place.pointer(pointer).cloned().unwrap_or(Value::Null),
        other => other.clone(),
    }
}

pub fn decorated(declared: &Value, args: &Value, connection: &str, mut value: Value) -> Value {
    if !declared.is_object() || !value.is_object() || value.get(REFERENCE).is_some() {
        return value;
    }
    let place = json!({ "args": args, "result": value });
    let mut found = json!({ "kind": declared["kind"], "connection": connection });
    for name in FIELDS {
        found[name] = picked(&declared[name], &place);
    }
    if let Some(reference) = Reference::read(&found) {
        value[REFERENCE] = reference.json();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_that_declares_a_reference_adds_it_to_its_result() {
        let declared =
            json!({ "kind": "thing", "subject": "/result/ref", "url": "/result/link", "done": "/result/closed" });
        let value = decorated(&declared, &json!({}), "c1", json!({ "ref": "T-1", "link": "u", "closed": true }));
        assert_eq!(
            value[REFERENCE],
            json!({ "kind": "thing", "subject": "T-1", "connection": "c1", "url": "u", "done": true })
        );
        let from_args = json!({ "kind": "thing", "subject": "/args/id", "state": "kept" });
        let value = decorated(&from_args, &json!({ "id": "T-2" }), "c1", json!({}));
        assert_eq!(
            (value[REFERENCE]["subject"].clone(), value[REFERENCE]["state"].clone()),
            (json!("T-2"), json!("kept"))
        );
    }

    #[test]
    fn an_action_names_its_call_with_the_argument_or_template_it_declares() {
        let mut spec = crate::ActionSpec::read("desk.note", json!({}), json!({}), domain::operation::Profile::conservative());
        assert_eq!(spec.named(&json!({ "id": "T-1" })), None);
        spec.label = "id".into();
        assert_eq!(spec.named(&json!({ "id": "T-1", "body": "oi" })).as_deref(), Some("T-1"));
        spec.label = "{id} · {n}".into();
        assert_eq!(spec.named(&json!({ "id": "T-1", "n": 2 })).as_deref(), Some("T-1 · 2"));
        assert_eq!(spec.named(&json!({ "id": "T-1" })), None, "a template left half filled names nothing");
    }

    #[test]
    fn nothing_declared_or_no_subject_leaves_the_result_alone() {
        assert_eq!(decorated(&Value::Null, &json!({}), "c", json!({ "a": 1 })), json!({ "a": 1 }));
        let declared = json!({ "kind": "thing", "subject": "/result/missing" });
        assert_eq!(decorated(&declared, &json!({}), "c", json!({ "a": 1 })), json!({ "a": 1 }));
        assert_eq!(decorated(&declared, &json!({}), "c", json!([1])), json!([1]));
    }
}
