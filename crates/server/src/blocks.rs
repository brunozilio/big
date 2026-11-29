use domain::Language;
use serde_json::{Value, json};
use store::ConnectionRecord;

use crate::marks::serving;

pub const SUBMIT: &str = "submit";

pub struct Place<'a> {
    pub connections: &'a [ConnectionRecord],
    pub waiting: bool,
    pub language: Language,
}

impl Place<'_> {
    fn connection(&self, capability: &str) -> String {
        serving(self.connections, capability).map(|record| record.id.clone()).unwrap_or_default()
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Null => String::new(),
        other => other["ref"].as_str().map_or_else(|| other.to_string(), str::to_owned),
    }
}

fn field(raw: &Value) -> Value {
    let name = raw["name"].as_str().or(raw["id"].as_str()).unwrap_or("value");
    let kind = raw["kind"].as_str().filter(|kind| ["text", "textarea", "select"].contains(kind)).unwrap_or("text");
    let mut value = json!({ "name": name, "label": raw["label"].as_str().unwrap_or(name), "kind": kind });
    for extra in ["value", "placeholder", "options", "mono"] {
        if !raw[extra].is_null() {
            value[extra] = raw[extra].clone();
        }
    }
    value
}

fn form(raw: &Value, language: Language) -> Value {
    let fields =
        raw["fields"].as_array().map(|fields| fields.iter().map(field).collect::<Vec<_>>()).unwrap_or_default();
    let label = raw["submit"]
        .as_str()
        .filter(|label| !label.trim().is_empty())
        .unwrap_or(language.pick("Send", "Enviar", "Enviar"));
    let mut value = json!({ "type": "form", "fields": fields, "submit": { "action": SUBMIT, "label": label } });
    if let Some(title) = raw["title"].as_str().filter(|title| !title.trim().is_empty()) {
        value["title"] = json!(title);
    }
    value
}

fn button(raw: &Value) -> Value {
    let action = raw["action"].as_str().or(raw["id"].as_str()).unwrap_or_default();
    let mut value = json!({ "action": action, "label": raw["label"].as_str().unwrap_or(action) });
    for extra in ["icon", "variant", "payload"] {
        if !raw[extra].is_null() {
            value[extra] = raw[extra].clone();
        }
    }
    value
}

fn one(place: &Place<'_>, raw: &Value) -> Option<Value> {
    let block = match raw["type"].as_str()? {
        "chat" => json!({ "type": "chat", "session": text(&raw["session"]), "composer": raw["composer"] == true }),
        "markdown" => json!({ "type": "markdown", "text": text(&raw["text"]), "muted": raw["muted"] == true }),
        "logs" => logs(raw, place.language),
        "calls" => json!({ "type": "calls", "calls": raw["calls"].as_array().cloned().unwrap_or_default() }),
        "form" => form(raw, place.language),
        "actions" => json!({
            "type": "actions",
            "buttons": raw["buttons"].as_array().map(|all| all.iter().map(button).collect::<Vec<_>>()).unwrap_or_default(),
        }),
        _ => declared(place, raw)?,
    };
    Some(block)
}

fn declared(place: &Place<'_>, raw: &Value) -> Option<Value> {
    let mut block = raw.as_object()?.clone();
    block.insert("waiting".to_owned(), json!(place.waiting));
    let named = block.get("connection").and_then(Value::as_str).is_some_and(|connection| !connection.is_empty());
    let capability = block.get("capability").and_then(Value::as_str).filter(|capability| !capability.is_empty());
    if let (false, Some(capability)) = (named, capability) {
        let serving = place.connection(capability);
        block.insert("connection".to_owned(), json!(serving));
    }
    Some(Value::Object(block))
}

fn logs(raw: &Value, language: Language) -> Value {
    if let Some(commands) = raw["commands"].as_array() {
        return json!({ "type": "logs", "commands": commands });
    }
    let command = json!({ "name": language.pick("Output", "Salida", "Saída"), "state": "done", "seconds": null, "log": text(&raw["text"]) });
    json!({ "type": "logs", "commands": [command] })
}

pub fn normalized(place: &Place<'_>, raw: &Value) -> Vec<Value> {
    let listed = match raw {
        Value::Array(all) => all.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    };
    listed.iter().filter_map(|block| one(place, block)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, capability: &str) -> ConnectionRecord {
        ConnectionRecord {
            id: id.into(),
            provider: "p".into(),
            label: id.into(),
            account: None,
            capabilities: vec![capability.into()],
            settings: json!({}),
        }
    }

    #[test]
    fn the_script_s_blocks_take_the_contract_s_shape_and_the_rest_pass_as_declared() {
        let connections = [record("t", "desk"), record("c", "host")];
        let place = Place { connections: &connections, waiting: true, language: Language::default() };
        let raw = json!([
            { "type": "chat", "session": "s1" },
            { "type": "ticket", "key": "K-1", "capability": "desk" },
            { "type": "diff", "change": "o/r#4", "capability": "host", "connection": "other" },
            { "type": "logs", "text": "ok" },
            { "type": "actions", "buttons": [{ "id": "retry", "label": "retry" }] },
            { "type": "declared", "rows": [1] },
            "not a block",
        ]);
        let blocks = normalized(&place, &raw);
        assert_eq!(blocks.len(), 6);
        assert_eq!(blocks[5], json!({ "type": "declared", "rows": [1], "waiting": true }), "a block the core does not know reaches the page as declared");
        assert_eq!(blocks[0], json!({ "type": "chat", "session": "s1", "composer": false }));
        assert_eq!(blocks[1], json!({ "type": "ticket", "key": "K-1", "capability": "desk", "connection": "t", "waiting": true }));
        assert_eq!(blocks[2]["connection"], "other", "a connection the block names is kept");
        assert_eq!(blocks[3]["commands"][0]["log"], "ok");
        assert_eq!(blocks[4]["buttons"][0]["action"], "retry");
    }

    #[test]
    fn a_form_keeps_its_title_and_submit_label_and_its_answer_reaches_the_step_as_is() {
        let place = Place { connections: &[], waiting: true, language: Language::default() };
        let raw = json!({ "type": "form", "title": "Onde criar a issue", "submit": "Criar issue", "fields": [
            { "name": "project", "label": "Projeto", "kind": "select", "options": [{ "value": "OPS", "label": "OPS" }] },
            { "name": "type", "label": "Tipo de issue", "kind": "date" },
        ] });
        let blocks = normalized(&place, &raw);
        assert_eq!(blocks[0]["title"], "Onde criar a issue");
        assert_eq!(blocks[0]["submit"], json!({ "action": SUBMIT, "label": "Criar issue" }));
        assert_eq!(blocks[0]["fields"][0]["options"][0]["value"], "OPS");
        assert_eq!(blocks[0]["fields"][1]["kind"], "text");
        let plain = normalized(&place, &json!({ "type": "form", "fields": [] }));
        assert_eq!(plain[0]["submit"]["label"], "Enviar");
        assert_eq!(plain[0].get("title"), None);
    }
}
