use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldPolicy {
    Local,
    Remote,
    #[default]
    Event,
}

pub mod locals {
    pub const STATUS: &str = "status";
    pub const IMPEDIMENT: &str = "impediment";
    pub const STATE: &str = "state";
}

pub const WAITING: &str = "waiting";
pub const ANY: &str = "*";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Local {
    Status,
    Impediment,
    State,
    Value(String),
}

impl Local {
    fn read(text: &str) -> Option<Local> {
        match text {
            locals::STATUS => Some(Local::Status),
            locals::IMPEDIMENT => Some(Local::Impediment),
            locals::STATE => Some(Local::State),
            pointer if pointer.starts_with('/') => Some(Local::Value(pointer.to_owned())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub action: String,
    #[serde(default)]
    pub args: Value,
}

impl Call {
    fn read(value: &Value) -> Option<Call> {
        let call = match value {
            Value::String(action) => Call { action: action.clone(), args: Value::Null },
            Value::Object(_) => serde_json::from_value(value.clone()).ok()?,
            _ => return None,
        };
        (!call.action.trim().is_empty()).then_some(call)
    }

    pub fn capability(&self) -> &str {
        self.action.split_once('.').map_or(self.action.as_str(), |(capability, _)| capability)
    }

    pub fn args_with(&self, vars: &Map<String, Value>) -> Value {
        filled(&self.args, vars)
    }
}

fn filled(template: &Value, vars: &Map<String, Value>) -> Value {
    match template {
        Value::String(text) => match text.strip_prefix('$').and_then(|name| vars.get(name)) {
            Some(value) => value.clone(),
            None => template.clone(),
        },
        Value::Object(fields) => {
            let kept = fields.iter().map(|(name, value)| (name.clone(), filled(value, vars)));
            Value::Object(kept.filter(|(_, value)| !value.is_null()).collect())
        }
        Value::Array(all) => Value::Array(all.iter().map(|value| filled(value, vars)).collect()),
        other => other.clone(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeclaredField {
    pub rule: FieldPolicy,
    pub on: String,
    pub local: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub read: Option<Call>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub reapply: Option<Call>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub event: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<String>,
}

impl DeclaredField {
    fn read(declared: &Value) -> Option<DeclaredField> {
        let mut field: DeclaredField = serde_json::from_value(declared.clone()).ok()?;
        field.read = declared.get("read").and_then(Call::read);
        field.reapply = declared.get("reapply").and_then(Call::read);
        (!field.on.is_empty() && Local::read(&field.local).is_some()).then_some(field)
    }

    pub fn local(&self) -> Option<Local> {
        Local::read(&self.local)
    }

    pub fn waiting(&self) -> bool {
        self.when.as_deref() == Some(WAITING)
    }

    pub fn event_for(&self, name: &str, remote: &Value) -> Option<String> {
        let capability = self.read.as_ref().map_or(self.on.as_str(), Call::capability);
        match &self.event {
            Value::String(kind) if !kind.is_empty() => Some(kind.clone()),
            Value::Object(kinds) => {
                let named = remote.as_str().and_then(|state| kinds.get(state));
                named.or_else(|| kinds.get(ANY)).and_then(Value::as_str).map(str::to_owned)
            }
            _ => Some(format!("{capability}.{name}.changed")),
        }
    }

    pub fn ends(&self, state: &str) -> bool {
        self.done.iter().any(|done| done.eq_ignore_ascii_case(state))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReconcilePolicy {
    fields: BTreeMap<String, DeclaredField>,
}

impl ReconcilePolicy {
    pub fn from_workflow(reconcile: &Value) -> ReconcilePolicy {
        let declared = reconcile.as_object().into_iter().flatten();
        let fields = declared.filter_map(|(name, field)| Some((name.clone(), DeclaredField::read(field)?)));
        ReconcilePolicy { fields: fields.collect() }
    }

    pub fn with(mut self, name: &str, field: DeclaredField) -> ReconcilePolicy {
        self.fields.insert(name.to_owned(), field);
        self
    }

    pub fn field(&self, name: &str) -> Option<&DeclaredField> {
        self.fields.get(name)
    }

    pub fn on<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = (&'a str, &'a DeclaredField)> + 'a {
        self.fields.iter().filter(move |(_, field)| field.on == kind).map(|(name, field)| (name.as_str(), field))
    }

    pub fn keeping<'a>(&'a self, local: &'a Local) -> impl Iterator<Item = (&'a str, &'a DeclaredField)> + 'a {
        let same = move |field: &DeclaredField| field.local().as_ref() == Some(local);
        self.fields.iter().filter(move |(_, field)| same(field)).map(|(name, field)| (name.as_str(), field))
    }

    pub fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fields.iter().filter_map(|(name, field)| match field.local() {
            Some(Local::Value(_)) => Some((name.as_str(), field.local.as_str())),
            _ => None,
        })
    }

    pub fn ends(&self, kind: &str, state: &str) -> bool {
        self.on(kind).any(|(_, field)| field.ends(state))
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_declared_field_names_the_reference_kind_it_reads_and_what_is_local() {
        let policy = ReconcilePolicy::from_workflow(&json!({
            "state": { "on": "ticket", "local": "status", "read": { "action": "desk.ticket", "args": { "id": "$subject" } }, "remote": "/status", "rule": "remote" },
            "flag": { "on": "ticket", "local": "impediment", "rule": "local" },
            "size": { "on": "ticket", "local": "/size", "remote": "/size" },
            "stage": { "on": "job", "local": "state", "done": ["over"], "event": { "over": "line.job.over" } },
            "bad": { "on": "ticket", "local": "nowhere" },
            "orphan": { "local": "status" },
        }));
        assert_eq!(policy.field("state").map(|field| field.rule), Some(FieldPolicy::Remote));
        assert_eq!(policy.field("flag").and_then(DeclaredField::local), Some(Local::Impediment));
        assert!(policy.field("bad").is_none() && policy.field("orphan").is_none());
        let kinds: Vec<&str> = policy.on("ticket").map(|(name, _)| name).collect();
        assert_eq!(kinds, ["flag", "size", "state"]);
        assert_eq!(policy.values().collect::<Vec<_>>(), [("size", "/size")]);
        assert!(policy.ends("job", "OVER") && !policy.ends("ticket", "over"));
        let stage = policy.field("stage").expect("stage");
        assert_eq!(stage.event_for("stage", &json!("over")).as_deref(), Some("line.job.over"));
        assert_eq!(stage.event_for("stage", &json!("on")), None);
        let size = policy.field("size").expect("size");
        assert_eq!(size.event_for("size", &json!(3)).as_deref(), Some("ticket.size.changed"));
    }

    #[test]
    fn a_call_fills_its_arguments_and_drops_what_is_missing() {
        let call = Call::read(&json!({ "action": "desk.move", "args": { "id": "$subject", "why": "$reason", "to": "$local", "n": [1, "$subject"] } }))
            .expect("call");
        let mut vars = Map::new();
        vars.insert("subject".into(), json!("T-1"));
        vars.insert("local".into(), json!("Done"));
        vars.insert("reason".into(), Value::Null);
        assert_eq!(call.args_with(&vars), json!({ "id": "T-1", "to": "Done", "n": [1, "T-1"] }));
        assert_eq!(call.capability(), "desk");
        assert_eq!(Call::read(&json!("desk.read")).map(|call| call.action), Some("desk.read".to_owned()));
        assert_eq!(Call::read(&json!("")), None);
    }

    #[test]
    fn nothing_declared_is_nothing_to_reconcile() {
        assert!(ReconcilePolicy::from_workflow(&json!(null)).is_empty());
        assert!(ReconcilePolicy::from_workflow(&json!({})).is_empty());
    }
}
