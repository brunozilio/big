use std::collections::BTreeMap;
use std::path::Path;

use domain::Language;
use serde::Serialize;
use serde_json::{Value, json};

use crate::evidence;
use crate::kinds::{self, RepositoryField};

const FILE: &str = content::declarations::REPOSITORY_DISCOVERY;
const PROMPT: &str = "prompt";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub kind: Option<String>,
    pub fields: BTreeMap<String, Value>,
    pub variables: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    pub prompt: Option<String>,
    pub variables: Vec<String>,
}

fn wanted() -> Vec<RepositoryField> {
    kinds::fields(Language::English).into_iter().filter(|field| !field.describe.is_empty()).collect()
}

pub fn asked(folder: &Path) -> Asked {
    let sources = evidence::sources();
    let variables = evidence::variables(folder, &sources);
    let seen = evidence::project(folder, &sources);
    if seen.is_empty() {
        return Asked { prompt: None, variables };
    }
    let data = json!({ "kinds": kinds::listed(Language::English), "fields": wanted(), "evidence": seen });
    let prompt = content::call(FILE, PROMPT, &data).and_then(|text| text.as_str().map(str::to_owned));
    Asked { prompt, variables }
}

fn object(answer: &str) -> Option<Value> {
    let (start, end) = (answer.find('{')?, answer.rfind('}')?);
    serde_json::from_str(answer.get(start..=end)?).ok().filter(Value::is_object)
}

pub fn understood(answer: &str, variables: Vec<String>) -> Option<Found> {
    let given = object(answer)?;
    let listed = kinds::listed(Language::English);
    let kind = given["kind"].as_str().filter(|key| listed.iter().any(|kind| kind.key == *key)).map(str::to_owned);
    let declared = wanted();
    let fields = declared
        .iter()
        .filter_map(|field| {
            let kept = kinds::normalized(&declared, &field.key, &given["fields"][&field.key]).ok()??;
            (kept.is_array() || kept.is_string()).then(|| (field.key.clone(), kept))
        })
        .collect();
    Some(Found { kind, fields, variables })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_keeps_only_what_the_content_declares() {
        kinds::declared_for_tests();
        let answer = r#"Here: {"kind": "library", "fields": {"run": " bun dev ", "verify": ["bun test", ""], "suiteFolder": "../out", "remote": "https://x/y", "rm": "x", "suite": {"a": 1}}}"#;
        let found = understood(answer, vec!["API_URL".into()]).expect("understood");
        assert_eq!(found.kind.as_deref(), Some("library"));
        assert_eq!(found.fields, BTreeMap::from([("run".into(), json!(["bun dev"])), ("verify".into(), json!(["bun test"]))]));
        assert_eq!(found.variables, ["API_URL"]);
        assert_eq!(understood(r#"{"kind": "castle"}"#, Vec::new()), Some(Found::default()));
        assert_eq!(understood("no json", Vec::new()), None);
        assert_eq!(understood("} {", Vec::new()), None);
    }

    #[test]
    fn a_folder_with_nothing_to_read_asks_no_model() {
        let folder = tempfile::tempdir().expect("dir");
        let asked = asked(folder.path());
        assert!(asked.prompt.is_none() && asked.variables.is_empty());
    }

    #[test]
    fn the_prompt_names_the_declared_kinds_and_fields_and_carries_the_evidence() {
        kinds::declared_for_tests();
        let folder = tempfile::tempdir().expect("dir");
        std::fs::write(folder.path().join(brand::INSTRUCTIONS), "run with make").expect("write");
        let prompt = asked(folder.path()).prompt.expect("prompt");
        for part in ["- library: code other repositories depend on", "- verify: ", "run with make", "\"verify\": [\"...\"]"] {
            assert!(prompt.contains(part), "{part}: {prompt}");
        }
        assert!(!prompt.contains("- remote"));
    }
}
