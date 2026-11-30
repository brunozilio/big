use serde::Deserialize;
use serde_json::Value;

use super::Facts;
use crate::Language;

const ID: &str = "id";
const LABEL: &str = "label";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Said {
    #[serde(default)]
    pub en: String,
    #[serde(default)]
    pub es: String,
    #[serde(default)]
    pub pt: String,
}

impl Said {
    pub fn or(&self, language: Language, fallback: &str) -> String {
        let said = language.pick(&self.en, &self.es, &self.pt).trim();
        if said.is_empty() { fallback.to_owned() } else { said.to_owned() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedValue {
    pub id: String,
    pub label: Said,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValuesFrom {
    Catalog { path: String, id: String, label: String },
    Fixed(Vec<FixedValue>),
}

impl ValuesFrom {
    pub fn catalog(path: &str) -> Self {
        Self::Catalog { path: path.to_owned(), id: ID.to_owned(), label: LABEL.to_owned() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec {
    pub key: String,
    pub label: Said,
    pub facts: Vec<String>,
    pub values: ValuesFrom,
}

impl FieldSpec {
    pub fn label(&self, language: Language) -> String {
        self.label.or(language, &self.key)
    }

    pub fn reads(&self, path: &str) -> bool {
        self.facts.iter().any(|fact| fact == path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

impl Choice {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into() }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawValue {
    Bare(String),
    Labeled {
        id: String,
        #[serde(default)]
        label: Said,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawValues {
    Path(String),
    Fixed(Vec<RawValue>),
    From {
        from: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawFacts {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct RawField {
    key: String,
    #[serde(default)]
    label: Said,
    #[serde(default)]
    fact: Option<RawFacts>,
    #[serde(default)]
    values: Option<RawValues>,
}

fn fixed(raw: RawValue) -> Option<FixedValue> {
    let (id, label) = match raw {
        RawValue::Bare(id) => (id, Said::default()),
        RawValue::Labeled { id, label } => (id, label),
    };
    let id = id.trim().to_owned();
    (!id.is_empty()).then_some(FixedValue { id, label })
}

fn step(text: Option<String>, fallback: &str) -> String {
    text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()).unwrap_or_else(|| fallback.to_owned())
}

fn values(raw: Option<RawValues>) -> ValuesFrom {
    match raw {
        Some(RawValues::Path(path)) => ValuesFrom::catalog(path.trim()),
        Some(RawValues::From { from, id, label }) => {
            ValuesFrom::Catalog { path: from.trim().to_owned(), id: step(id, ID), label: step(label, LABEL) }
        }
        Some(RawValues::Fixed(listed)) => ValuesFrom::Fixed(listed.into_iter().filter_map(fixed).collect()),
        None => ValuesFrom::Fixed(Vec::new()),
    }
}

fn paths(raw: Option<RawFacts>, key: &str) -> Vec<String> {
    let listed = match raw {
        Some(RawFacts::One(one)) => vec![one],
        Some(RawFacts::Many(many)) => many,
        None => Vec::new(),
    };
    let mut kept: Vec<String> = Vec::new();
    for path in listed.iter().map(|path| path.trim()).filter(|path| !path.is_empty()) {
        if !kept.iter().any(|known| known == path) {
            kept.push(path.to_owned());
        }
    }
    if kept.is_empty() { vec![key.to_owned()] } else { kept }
}

pub fn read_fields(value: &Value) -> Vec<FieldSpec> {
    let listed = value.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut kept: Vec<FieldSpec> = Vec::new();
    for entry in listed {
        let Ok(raw) = serde_json::from_value::<RawField>(entry.clone()) else { continue };
        let key = raw.key.trim().to_owned();
        if key.is_empty() || kept.iter().any(|known| known.key == key) {
            continue;
        }
        let facts = paths(raw.fact, &key);
        kept.push(FieldSpec { key, label: raw.label, facts, values: values(raw.values) });
    }
    kept
}

pub fn reading(fields: &[FieldSpec], path: &str) -> Vec<String> {
    fields.iter().filter(|field| field.reads(path)).map(|field| field.key.clone()).collect()
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

fn found<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').filter(|step| !step.is_empty()).try_fold(value, |current, step| match current {
        Value::Array(listed) => step.parse::<usize>().ok().and_then(|index| listed.get(index)),
        _ => current.get(step),
    })
}

pub fn at(value: &Value, path: &str) -> Vec<String> {
    match found(value, path) {
        Some(Value::Array(listed)) => listed.iter().filter_map(scalar).collect(),
        Some(one) => scalar(one).into_iter().collect(),
        None => Vec::new(),
    }
}

pub fn facts_of(document: &Value, fields: &[FieldSpec]) -> Facts {
    let mut facts = Facts::default();
    for field in fields {
        facts.set(&field.key, field.facts.iter().flat_map(|path| at(document, path)).collect());
    }
    facts
}

fn listed_choice(item: &Value, id: &str, label: &str) -> Option<Choice> {
    let id = scalar(item).or_else(|| found(item, id).and_then(scalar))?;
    let id = id.trim().to_owned();
    if id.is_empty() {
        return None;
    }
    let label =
        found(item, label).and_then(scalar).filter(|label| !label.trim().is_empty()).unwrap_or_else(|| id.clone());
    Some(Choice { id, label })
}

pub fn choices(catalog: &Value, field: &FieldSpec, language: Language) -> Vec<Choice> {
    let mut kept: Vec<Choice> = Vec::new();
    let all = match &field.values {
        ValuesFrom::Fixed(fixed) => {
            fixed.iter().map(|value| Choice::new(value.id.clone(), value.label.or(language, &value.id))).collect()
        }
        ValuesFrom::Catalog { path, id, label } => match found(catalog, path) {
            Some(Value::Array(items)) => items.iter().filter_map(|item| listed_choice(item, id, label)).collect(),
            _ => Vec::new(),
        },
    };
    for choice in all {
        if !kept.iter().any(|known| known.id == choice.id) {
            kept.push(choice);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fields_are_read_from_a_declaration_with_paths_or_fixed_values() {
        let read = read_fields(&json!([
            { "key": "who", "fact": "a.b", "values": "people", "label": { "en": "Who", "pt": "Quem" } },
            { "key": "level", "fact": ["x.level", " ", "y.level", "x.level"], "values": ["low", { "id": "high", "label": { "en": "High" } }] },
            { "key": "who", "fact": "c", "values": "groups" },
            { "key": " ", "values": "groups" },
            { "key": "bare" },
            { "key": "rich", "values": { "from": "things.all", "label": "name" } },
            "nonsense",
        ]));
        let keys: Vec<&str> = read.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["who", "level", "bare", "rich"]);
        assert_eq!(
            (read[0].label(Language::Portuguese), read[0].label(Language::Spanish)),
            ("Quem".into(), "who".into())
        );
        assert_eq!((read[0].facts.clone(), &read[0].values), (vec!["a.b".to_owned()], &ValuesFrom::catalog("people")));
        assert_eq!(read[1].facts, ["x.level", "y.level"]);
        let ValuesFrom::Fixed(fixed) = &read[1].values else { panic!("fixed values") };
        assert_eq!(fixed.iter().map(|value| value.id.as_str()).collect::<Vec<_>>(), ["low", "high"]);
        assert_eq!(fixed[1].label.or(Language::English, "high"), "High");
        assert_eq!((read[2].facts.clone(), &read[2].values), (vec!["bare".to_owned()], &ValuesFrom::Fixed(Vec::new())));
        let rich = ValuesFrom::Catalog { path: "things.all".into(), id: "id".into(), label: "name".into() };
        assert_eq!(read[3].values, rich);
        assert_eq!(reading(&read, "y.level"), ["level"]);
    }

    #[test]
    fn a_path_reads_scalars_and_lists_and_ignores_what_is_missing() {
        let value = json!({ "a": { "b": ["x", 2, true, ["deep"], { "c": 1 }] }, "n": null });
        assert_eq!(at(&value, "a.b"), ["x", "2", "true"]);
        assert_eq!(at(&value, "a.b.0"), ["x"]);
        assert!(at(&value, "a.missing").is_empty() && at(&value, "n").is_empty() && at(&value, "a").is_empty());
    }

    #[test]
    fn facts_union_every_path_a_field_reads() {
        let fields = read_fields(&json!([{ "key": "group", "fact": ["one.list", "two", "none"] }, { "key": "x" }]));
        let document = json!({ "one": { "list": ["g1", "g2"] }, "two": "g2", "x": 3 });
        let facts = facts_of(&document, &fields);
        assert_eq!(
            (facts.of("group"), facts.of("x")),
            (&["g1".to_owned(), "g2".to_owned()][..], &["3".to_owned()][..])
        );
    }

    #[test]
    fn values_come_from_a_catalog_path_with_sub_paths_or_from_a_fixed_list() {
        let catalog = json!({
            "plain": [{ "id": "a", "label": "A" }, { "id": "b" }, "c", { "label": "no id" }, { "id": "a", "label": "again" }],
            "deep": { "list": [{ "key": 7, "info": { "name": "Seven" } }] },
        });
        let field = |values: Value| read_fields(&json!([{ "key": "k", "values": values }])).remove(0);
        let ids = |values: Value| choices(&catalog, &field(values), Language::English);
        assert_eq!(ids(json!("plain")), [Choice::new("a", "A"), Choice::new("b", "b"), Choice::new("c", "c")]);
        let deep = json!({ "from": "deep.list", "id": "key", "label": "info.name" });
        assert_eq!(ids(deep), [Choice::new("7", "Seven")]);
        assert!(ids(json!("missing")).is_empty());
        let fixed = json!([{ "id": "x", "label": { "en": "Ex" } }, "y"]);
        assert_eq!(ids(fixed), [Choice::new("x", "Ex"), Choice::new("y", "y")]);
    }
}
