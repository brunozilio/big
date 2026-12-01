use domain::workflow::{Binding, WorkItem, WorkflowEvent};
use serde_json::{Value, json};

use crate::format;

const ITEM_LANE: &str = Binding::LANE;
const BASE: &str = Binding::BASE;

const RETIRED_ORIGIN: &str = "issue";

fn retired_origin(input: &Value) -> Option<String> {
    let given = &input[RETIRED_ORIGIN];
    let subject = given["key"].as_str().or(given.as_str()).map(str::trim).filter(|subject| !subject.is_empty())?;
    Some(subject.to_owned())
}

pub(crate) fn origin(input: &mut Value) {
    let Some(subject) = retired_origin(input) else { return };
    let sources = input["sources"].as_array().map(Vec::as_slice).unwrap_or_default();
    if sources.iter().any(|source| source["subject"] == subject.as_str()) || !input.is_object() {
        return;
    }
    let connection = input["connection"].as_str().filter(|connection| !connection.is_empty()).map(str::to_owned);
    let source = json!({ "kind": RETIRED_ORIGIN, "connection": connection, "subject": subject });
    let mut listed = vec![source];
    listed.extend(sources.iter().cloned());
    input["sources"] = Value::Array(listed);
}

pub(crate) fn event(text: &str) -> serde_json::Result<Option<WorkflowEvent>> {
    let mut value: Value = serde_json::from_str(text)?;
    let mark = format::unmarked(&mut value);
    if value["type"] == "item_created" {
        origin(&mut value["data"]["input"]);
    }
    let data = &value["data"];
    let upgraded = match value["type"].as_str() {
        Some("branched") => Some(bound("", ITEM_LANE, &data["name"], true)),
        Some("base_chosen") => Some(bound(data["repository"].as_str().unwrap_or_default(), BASE, &data["base"], false)),
        _ => None,
    };
    let value = upgraded.map_or(value, |data| json!({ "type": "bound", "data": data }));
    let written = if mark > format::FORMAT { value.clone() } else { Value::Null };
    let event = WorkflowEvent::decoded(value)?;
    if let Some(event) = &event {
        format::whole(mark, &written, event)?;
    }
    Ok(event)
}

fn bound(connection: &str, kind: &str, value: &Value, keep: bool) -> Value {
    json!({ "binding": { "connection": connection, "kind": kind, "value": value }, "keep": keep })
}

pub(crate) fn item(text: &str) -> serde_json::Result<WorkItem> {
    let mut value: Value = serde_json::from_str(text)?;
    let mark = format::unmarked(&mut value);
    if mark < format::FORMAT {
        return Err(format::older());
    }
    origin(&mut value["input"]);
    if let Some(fields) = value.as_object_mut()
        && let Some(lane) = fields.remove(ITEM_LANE).filter(Value::is_string)
    {
        let bindings = fields.entry("bindings").or_insert_with(|| json!([]));
        let known = bindings
            .as_array()
            .is_some_and(|all| all.iter().any(|binding| binding["connection"] == "" && binding["kind"] == ITEM_LANE));
        if let (Some(all), false) = (bindings.as_array_mut(), known) {
            all.push(json!({ "connection": "", "kind": ITEM_LANE, "value": lane }));
        }
    }
    let written = if mark > format::FORMAT { value.clone() } else { Value::Null };
    let item = serde_json::from_value(value)?;
    format::whole(mark, &written, &item)?;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_lane_event_becomes_a_kept_item_binding() {
        let read = event(r#"{"type":"branched","data":{"name":"big/x"}}"#).expect("read");
        assert_eq!(
            read,
            Some(WorkflowEvent::Bound { binding: Binding::new("", ITEM_LANE, json!("big/x")), keep: true })
        );
    }

    #[test]
    fn a_retired_chosen_base_becomes_a_binding_of_its_repository() {
        let read = event(r#"{"type":"base_chosen","data":{"repository":"web","base":"main"}}"#).expect("read");
        assert_eq!(read, Some(WorkflowEvent::Bound { binding: Binding::new("web", BASE, json!("main")), keep: false }));
    }

    #[test]
    fn current_events_read_as_they_are() {
        let named = serde_json::to_string(&WorkflowEvent::Named { title: "t".into() }).expect("named");
        assert_eq!(event(&named).expect("read"), Some(WorkflowEvent::Named { title: "t".into() }));
        assert_eq!(event(r#"{"type":"heads_up","data":{}}"#).expect("retired"), None);
        let bound = WorkflowEvent::Bound { binding: Binding::new("c", "k", json!({ "n": 1 })), keep: false };
        assert_eq!(event(&serde_json::to_string(&bound).expect("bound")).expect("read"), Some(bound));
    }

    #[test]
    fn an_item_saved_with_its_retired_origin_field_lists_it_as_its_first_source() {
        let mut saved = serde_json::to_value(WorkItem::default()).expect("item");
        saved["input"] = json!({ "issue": "K-1", "connection": "c", "sources": [{ "kind": "other", "subject": "x" }] });
        let loaded = item(&saved.to_string()).expect("loaded");
        assert_eq!(loaded.input["sources"][0], json!({ "kind": "issue", "connection": "c", "subject": "K-1" }));
        assert_eq!(loaded.input["sources"][1]["subject"], "x");
        let again = item(&serde_json::to_string(&loaded).expect("saved")).expect("again");
        assert_eq!(again.input["sources"].as_array().map(Vec::len), Some(2), "only once");
        let created = r#"{"type":"item_created","data":{"id":"i","workflow":"w","parent":null,"input":{"issue":{"key":"K-2"}}}}"#;
        let Some(WorkflowEvent::ItemCreated { input, .. }) = event(created).expect("read") else { panic!("created") };
        assert_eq!(input["sources"], json!([{ "kind": "issue", "connection": null, "subject": "K-2" }]));
    }

    #[test]
    fn an_item_saved_with_its_lane_loads_it_as_a_binding() {
        let mut saved = serde_json::to_value(WorkItem::default()).expect("item");
        saved[ITEM_LANE] = json!("big/x");
        let loaded = item(&saved.to_string()).expect("loaded");
        assert_eq!(loaded.bound("", ITEM_LANE).and_then(Binding::text), Some("big/x"));
        saved[ITEM_LANE] = Value::Null;
        assert!(item(&saved.to_string()).expect("no lane").bindings.is_empty());
    }
}
