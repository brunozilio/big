use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SOURCES: &str = "sources";
pub const REFERENCE: &str = "reference";
pub const REFERENCES: &str = "references";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub kind: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub done: bool,
}

fn filled(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_owned),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

impl Reference {
    pub fn read(value: &Value) -> Option<Reference> {
        Some(Reference {
            kind: filled(&value["kind"])?,
            subject: filled(&value["subject"])?,
            connection: filled(&value["connection"]),
            state: filled(&value["state"]),
            url: filled(&value["url"]),
            done: value["done"] == Value::Bool(true),
        })
    }

    pub fn listed(value: &Value) -> Vec<Reference> {
        match value {
            Value::Array(all) => all.iter().filter_map(Reference::read).collect(),
            Value::Object(_) => Reference::read(value).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    pub fn same(&self, other: &Reference) -> bool {
        self.kind == other.kind && self.subject == other.subject
    }

    pub fn learn(&mut self, newer: Reference) {
        self.connection = self.connection.take().or(newer.connection);
        self.state = newer.state.or(self.state.take());
        self.url = self.url.take().or(newer.url);
        self.done = self.done || newer.done;
    }

    pub fn observe(&mut self, data: &Value) {
        if let Some(state) = filled(&data["state"]) {
            self.state = Some(state);
        }
        if let Some(done) = data["done"].as_bool() {
            self.done = done;
        }
    }

    pub fn json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

pub fn keep(found: &mut Vec<Reference>, reference: Reference) {
    match found.iter_mut().find(|known| known.same(&reference)) {
        Some(known) => known.learn(reference),
        None => found.push(reference),
    }
}

pub fn sources(input: &Value) -> Vec<Reference> {
    Reference::listed(&input[SOURCES])
}

pub fn origin(input: &Value) -> Option<Reference> {
    sources(input).into_iter().next()
}

pub fn mentions(input: &Value, subject: &str) -> bool {
    sources(input).iter().any(|source| source.subject == subject)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_needs_a_kind_and_a_subject_and_keeps_what_it_learns() {
        assert_eq!(Reference::read(&json!({ "kind": "k" })), None);
        let mut found = Vec::new();
        keep(&mut found, Reference { kind: "k".into(), subject: "s".into(), ..Reference::default() });
        let later = json!({ "kind": "k", "subject": "s", "connection": "c", "state": "open", "url": "u" });
        keep(&mut found, Reference::read(&later).expect("read"));
        keep(&mut found, Reference { kind: "other".into(), subject: "s".into(), ..Reference::default() });
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].connection.as_deref(), found[0].state.as_deref()), (Some("c"), Some("open")));
        found[0].observe(&json!({ "state": "shut", "done": true }));
        assert_eq!((found[0].state.as_deref(), found[0].done), (Some("shut"), true));
    }

    #[test]
    fn the_first_source_is_the_origin_of_an_item() {
        let input = json!({ "sources": [{ "kind": "k", "subject": 7 }, { "kind": "j", "subject": "x" }] });
        assert_eq!(origin(&input).map(|found| found.subject), Some("7".to_owned()));
        assert!(mentions(&input, "x"));
        assert_eq!(origin(&json!({})), None);
    }
}
