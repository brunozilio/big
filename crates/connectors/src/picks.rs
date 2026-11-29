use domain::Language;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::descriptor::Presentation;

pub const DEFAULTS: (&str, &str) = ("picks.ts", "PICKS");
pub const QUERY: &str = "{query}";
pub const BOUND: &str = "{bound}";
pub const PROVIDER: &str = "{provider}";
const LIMIT: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PickRow {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub badge: String,
    pub default: String,
    pub muted: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PickBadge {
    pub field: String,
    pub label: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PickSpec {
    pub key: String,
    pub capability: String,
    pub label: Value,
    pub placeholder: Value,
    pub empty: Value,
    pub start: Value,
    pub icon: Option<String>,
    pub action: String,
    pub args: Map<String, Value>,
    pub scope: String,
    pub list: Option<String>,
    pub row: PickRow,
    pub badge: Option<PickBadge>,
    pub becomes: Value,
    pub typed: Vec<Value>,
    pub excludes: Vec<String>,
    pub hidden: bool,
}

fn localized(text: &Value, language: Language, provider: &str) -> Value {
    let code = match language {
        Language::English => "en",
        Language::Spanish => "es",
        Language::Portuguese => "pt",
    };
    let chosen = match text {
        Value::Object(map) => map.get(code).or_else(|| map.get("pt")).and_then(Value::as_str).unwrap_or_default(),
        Value::String(text) => text.as_str(),
        _ => return Value::Null,
    };
    json!(chosen.replace(PROVIDER, provider))
}

fn searches(args: &Map<String, Value>) -> bool {
    args.values().any(|value| value.as_str().is_some_and(|text| text.contains(QUERY)))
}

impl PickSpec {
    pub fn usable(&self) -> bool {
        !self.key.is_empty() && !self.action.is_empty() && !self.capability.is_empty() && !self.hidden
    }

    pub fn source(&self) -> Option<&str> {
        self.becomes["source"].as_str().filter(|kind| !kind.is_empty())
    }

    pub fn shown(&self, language: Language, provider: &str) -> Value {
        let text = |value: &Value| localized(value, language, provider);
        let mut becomes = self.becomes.clone();
        if let Some(label) = becomes.get("label").cloned() {
            becomes["label"] = text(&label);
        }
        json!({
            "key": self.key, "capability": self.capability, "label": text(&self.label),
            "placeholder": text(&self.placeholder), "empty": text(&self.empty), "start": text(&self.start),
            "icon": self.icon, "scope": if self.scope.is_empty() { "application" } else { self.scope.as_str() },
            "badge": self.badge.as_ref().map(|badge| text(&badge.label)),
            "becomes": becomes, "typed": self.typed, "excludes": self.excludes, "searches": searches(&self.args),
        })
    }

    pub fn args(&self, query: &str, bound: &str) -> Value {
        let filled = self
            .args
            .iter()
            .filter_map(|(name, value)| {
                let Some(text) = value.as_str() else { return Some((name.clone(), value.clone())) };
                if text.contains(BOUND) && bound.is_empty() {
                    return None;
                }
                Some((name.clone(), json!(text.replace(QUERY, query).replace(BOUND, bound))))
            })
            .collect();
        Value::Object(filled)
    }

    pub fn rows(&self, result: &Value, query: &str) -> Vec<Value> {
        let listed = match self.list.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => &result[name],
            None if result.is_array() => result,
            None => &result["items"],
        };
        let wanted = query.trim().to_lowercase();
        let local = !searches(&self.args) && !wanted.is_empty();
        listed
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|found| self.row_of(found))
            .filter(|row| !row["key"].as_str().unwrap_or_default().is_empty())
            .filter(|row| !local || matches(row, &wanted))
            .take(LIMIT)
            .collect()
    }

    fn row_of(&self, found: &Value) -> Value {
        let field = |name: &str| if name.is_empty() { Value::Null } else { at(found, name) };
        let flag = |name: &str| truthy(&field(name));
        let badge = self.badge.as_ref().is_some_and(|badge| truthy(&at(found, &badge.field)));
        json!({
            "key": text(&field(&self.row.key)), "title": text(&field(&self.row.title)),
            "detail": text(&field(&self.row.detail)), "badge": badge,
            "default": flag(&self.row.default), "muted": flag(&self.row.muted),
        })
    }
}

fn at(found: &Value, path: &str) -> Value {
    path.split('.').fold(found, |value, name| &value[name]).clone()
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn matches(row: &Value, wanted: &str) -> bool {
    ["key", "title", "detail"].iter().any(|name| row[*name].as_str().is_some_and(|text| text.to_lowercase().contains(wanted)))
}

pub fn read(raw: &[Value]) -> Vec<PickSpec> {
    raw.iter()
        .filter_map(|found| serde_json::from_value::<PickSpec>(found.clone()).ok())
        .filter(|spec| !spec.key.is_empty())
        .collect()
}

pub fn defaults() -> Vec<PickSpec> {
    let found = content::value(DEFAULTS.0, DEFAULTS.1).unwrap_or_default();
    read(found.as_array().map(Vec::as_slice).unwrap_or_default())
}

pub fn declared(look: &Presentation, capabilities: &[String], defaults: &[PickSpec]) -> Vec<PickSpec> {
    let own = read(&look.picks);
    let offered = |spec: &PickSpec| capabilities.iter().any(|capability| capability == &spec.capability);
    let inherited = defaults.iter().filter(|spec| !own.iter().any(|mine| mine.key == spec.key)).cloned();
    own.iter().cloned().chain(inherited).filter(|spec| spec.usable() && offered(spec)).collect()
}

pub fn find(look: &Presentation, capabilities: &[String], key: &str) -> Option<PickSpec> {
    declared(look, capabilities, &defaults()).into_iter().find(|spec| spec.key == key)
}

#[cfg(test)]
mod tests;
