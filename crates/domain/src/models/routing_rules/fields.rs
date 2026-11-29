use serde::Deserialize;
use serde_json::Value;

use crate::Language;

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
    List(String),
    Fixed(Vec<FixedValue>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec {
    pub key: String,
    pub label: Said,
    pub fact: String,
    pub values: ValuesFrom,
}

impl FieldSpec {
    pub fn label(&self, language: Language) -> String {
        self.label.or(language, &self.key)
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
    List(String),
    Fixed(Vec<RawValue>),
}

#[derive(Deserialize)]
struct RawField {
    key: String,
    #[serde(default)]
    label: Said,
    #[serde(default)]
    fact: String,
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

fn values(raw: Option<RawValues>) -> ValuesFrom {
    match raw {
        Some(RawValues::List(name)) => ValuesFrom::List(name.trim().to_owned()),
        Some(RawValues::Fixed(listed)) => ValuesFrom::Fixed(listed.into_iter().filter_map(fixed).collect()),
        None => ValuesFrom::Fixed(Vec::new()),
    }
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
        let fact = Some(raw.fact.trim().to_owned()).filter(|fact| !fact.is_empty()).unwrap_or_else(|| key.clone());
        kept.push(FieldSpec { key, label: raw.label, fact, values: values(raw.values) });
    }
    kept
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fields_are_read_from_a_declaration_with_lists_or_fixed_values() {
        let read = read_fields(&json!([
            { "key": "who", "fact": "person", "values": "people", "label": { "en": "Who", "pt": "Quem" } },
            { "key": "level", "fact": "input.level", "values": ["low", { "id": "high", "label": { "en": "High" } }] },
            { "key": "who", "fact": "teams", "values": "teams" },
            { "key": " ", "values": "teams" },
            { "key": "bare" },
            "nonsense",
        ]));
        let keys: Vec<&str> = read.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["who", "level", "bare"]);
        assert_eq!(
            (read[0].label(Language::Portuguese), read[0].label(Language::Spanish)),
            ("Quem".into(), "who".into())
        );
        assert_eq!(read[0].values, ValuesFrom::List("people".into()));
        let ValuesFrom::Fixed(fixed) = &read[1].values else { panic!("fixed values") };
        assert_eq!(fixed.iter().map(|value| value.id.as_str()).collect::<Vec<_>>(), ["low", "high"]);
        assert_eq!(fixed[1].label.or(Language::English, "high"), "High");
        assert_eq!((read[2].fact.as_str(), &read[2].values), ("bare", &ValuesFrom::Fixed(Vec::new())));
    }
}
