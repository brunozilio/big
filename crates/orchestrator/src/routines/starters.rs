use std::path::Path;

use domain::Language;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::understood_in;

const FOLDER: &str = "routines/starters/";
const FILE: &str = ".ts";
const TEST: &str = ".test.ts";
const EXPORT: &str = "routines";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Starter {
    pub id: String,
    pub area: String,
    pub title: String,
    pub description: String,
    pub workflow: String,
    pub text: String,
    pub cron: String,
    pub zone: String,
    pub business_days: bool,
    pub needs: Vec<String>,
    pub input: Value,
}

fn completed(root: Option<&Path>, language: Language, mut starter: Starter, area: &str) -> Option<Starter> {
    starter.id = starter.id.trim().to_owned();
    if starter.id.is_empty() || starter.workflow.trim().is_empty() {
        return None;
    }
    if starter.cron.trim().is_empty() {
        let found = understood_in(root, &starter.text, language).read()?;
        starter.cron = found.cron;
        starter.business_days |= found.business_days;
        if starter.zone.trim().is_empty() {
            starter.zone = found.zone.unwrap_or_default();
        }
    }
    if !starter.input.is_object() {
        starter.input = json!({});
    }
    starter.id = format!("{area}/{}", starter.id);
    starter.area = area.to_owned();
    Some(starter)
}

fn declared(root: Option<&Path>, language: Language, area: &str, found: Value) -> Vec<Starter> {
    let listed = found.as_array().cloned().unwrap_or_default();
    listed
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Starter>(entry).ok())
        .filter_map(|starter| completed(root, language, starter, area))
        .collect()
}

pub fn starters_in(root: Option<&Path>, language: Language) -> Vec<Starter> {
    let asked = json!({ "language": language.code() });
    let mut all: Vec<Starter> = Vec::new();
    for path in content::listed_in(root, FOLDER).into_iter().filter(|path| path.ends_with(FILE) && !path.ends_with(TEST)) {
        let area = path.trim_start_matches(FOLDER).trim_end_matches(FILE).to_owned();
        if area.is_empty() || area.contains('/') {
            continue;
        }
        let found = content::call_in(root, &path, EXPORT, &asked).unwrap_or_default();
        for starter in declared(root, language, &area, found) {
            if !all.iter().any(|known| known.id == starter.id) {
                all.push(starter);
            }
        }
    }
    all
}

pub fn starters(language: Language) -> Vec<Starter> {
    starters_in(content::folder().as_deref(), language)
}
