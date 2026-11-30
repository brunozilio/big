use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{BACKGROUND, Feature, TierSpec};
use crate::approval::PermissionMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose<'a> {
    Background,
    Feature(Feature),
    Mode(PermissionMode),
    Agent(&'a str),
}

impl TierSpec {
    pub fn assigned(&self) -> bool {
        self.purposes.is_some() || self.modes.is_some() || self.agents.is_some()
    }

    pub fn serves(&self, purpose: Purpose<'_>) -> bool {
        match purpose {
            Purpose::Background => says(&self.purposes, |word| word.eq_ignore_ascii_case(BACKGROUND)),
            Purpose::Feature(feature) => says(&self.purposes, |word| Feature::named(word) == Some(feature)),
            Purpose::Mode(mode) => says(&self.modes, |word| crate::command::mode_named(word) == Some(mode)),
            Purpose::Agent(name) => says(&self.agents, |word| word == name),
        }
    }
}

fn says(listed: &Option<Vec<String>>, wanted: impl Fn(&str) -> bool) -> bool {
    listed.iter().flatten().any(|word| wanted(word))
}

pub(super) fn words<'de, D: Deserializer<'de>>(source: D) -> Result<Option<Vec<String>>, D::Error> {
    let kept = |word: &str| Some(word.trim().to_owned()).filter(|word| !word.is_empty());
    Ok(match Value::deserialize(source)? {
        Value::String(word) => Some(kept(&word).into_iter().collect()),
        Value::Array(listed) => Some(listed.iter().filter_map(Value::as_str).filter_map(kept).collect()),
        _ => None,
    })
}
