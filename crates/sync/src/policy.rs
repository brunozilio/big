use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldPolicy {
    Local,
    Remote,
    #[default]
    Event,
}

pub mod field_kinds {
    pub const STATUS: &str = "status";
    pub const IMPEDIMENT: &str = "impediment";
    pub const PULL_REQUEST: &str = "pull_request";
    pub const PIPELINE: &str = "pipeline";
    pub const VALUE: &str = "value";
}

pub mod subjects {
    pub const ISSUE: &str = "issue";
    pub const PULL_REQUEST: &str = "pull_request";
    pub const RUN: &str = "run";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeclaredField {
    pub rule: FieldPolicy,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reapply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
}

impl DeclaredField {
    pub fn ruled(kind: &str, rule: FieldPolicy) -> DeclaredField {
        DeclaredField { rule, kind: kind.to_owned(), ..DeclaredField::default() }
    }

    fn read(name: &str, declared: &Value) -> Option<DeclaredField> {
        let mut field = match declared {
            Value::String(_) => {
                DeclaredField { rule: serde_json::from_value(declared.clone()).ok()?, ..DeclaredField::default() }
            }
            Value::Object(_) => serde_json::from_value(declared.clone()).ok()?,
            _ => return None,
        };
        if field.kind.is_empty() {
            name.clone_into(&mut field.kind);
        }
        Some(field)
    }

    pub fn is_value_on(&self, subject: &str) -> bool {
        self.kind == field_kinds::VALUE && self.on.as_deref() == Some(subject)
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
        let fields = declared.filter_map(|(name, field)| Some((name.clone(), DeclaredField::read(name, field)?)));
        ReconcilePolicy { fields: fields.collect() }
    }

    pub fn with(mut self, name: &str, field: DeclaredField) -> ReconcilePolicy {
        self.fields.insert(name.to_owned(), field);
        self
    }

    pub fn field(&self, name: &str) -> Option<&DeclaredField> {
        self.fields.get(name)
    }

    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = (&'a str, &'a DeclaredField)> + 'a {
        self.fields.iter().filter(move |(_, field)| field.kind == kind).map(|(name, field)| (name.as_str(), field))
    }

    pub fn values_on<'a>(&'a self, subject: &'a str) -> impl Iterator<Item = (&'a str, &'a DeclaredField)> + 'a {
        self.fields
            .iter()
            .filter(move |(_, field)| field.is_value_on(subject))
            .map(|(name, field)| (name.as_str(), field))
    }

    pub fn values(&self) -> impl Iterator<Item = (&str, &DeclaredField)> {
        self.fields
            .iter()
            .filter(|(_, field)| field.kind == field_kinds::VALUE)
            .map(|(name, field)| (name.as_str(), field))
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
    fn every_declared_field_is_an_entry_and_a_bare_rule_takes_its_name_as_kind() {
        let policy = ReconcilePolicy::from_workflow(&json!({
            "state": "remote",
            "blocked": { "kind": "impediment", "rule": "local" },
            "priority": { "kind": "value", "on": "issue", "remote": "/priority", "local": "/priority", "rule": "remote" },
        }));
        assert_eq!(policy.field("state"), Some(&DeclaredField::ruled("state", FieldPolicy::Remote)));
        assert_eq!(policy.field("blocked"), Some(&DeclaredField::ruled(field_kinds::IMPEDIMENT, FieldPolicy::Local)));
        let found: Vec<&str> = policy.values_on(subjects::ISSUE).map(|(name, _)| name).collect();
        assert_eq!(found, ["priority"]);
        assert!(policy.field("status").is_none());
    }

    #[test]
    fn nothing_declared_is_nothing_to_reconcile_and_a_bad_entry_drops_alone() {
        assert!(ReconcilePolicy::from_workflow(&json!(null)).is_empty());
        assert!(ReconcilePolicy::from_workflow(&json!({})).is_empty());
        let policy = ReconcilePolicy::from_workflow(&json!({ "status": "nope", "pipeline": "local" }));
        assert!(policy.field("status").is_none());
        assert_eq!(policy.field("pipeline").map(|field| field.rule), Some(FieldPolicy::Local));
    }
}
