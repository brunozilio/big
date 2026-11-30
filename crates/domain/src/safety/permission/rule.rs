use serde::{Deserialize, Serialize};

use super::consent::Source;
use super::reach::{Reach, Within};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Grant {
    Command(String),
    Site(String),
    Tool(String),
}

impl Grant {
    pub fn tidy(self) -> Option<Self> {
        let clean =
            |text: String| Some(text.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        match self {
            Self::Command(text) => clean(text).map(Self::Command),
            Self::Tool(text) => clean(text).filter(|tool| tool_named(tool)).map(Self::Tool),
            Self::Site(text) => clean(site_of(&text)).map(Self::Site),
        }
    }
}

fn tool_named(tool: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    match tool.strip_prefix("mcp__").map(|rest| rest.split_once("__")) {
        Some(Some((server, name))) => word(server) && (name == "*" || word(name.strip_suffix('*').unwrap_or(name))),
        Some(None) => false,
        None => tool.starts_with(|c: char| c.is_ascii_uppercase()) && tool.chars().all(|c| c.is_ascii_alphanumeric()),
    }
}

fn site_of(text: &str) -> String {
    let text = text.trim();
    if text == "*" {
        return text.to_owned();
    }
    match text.strip_prefix("*.") {
        Some(rest) => crate::site::site(rest).map(|site| format!("*.{site}")).unwrap_or_default(),
        None => crate::site::site(text).unwrap_or_default(),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behavior {
    #[default]
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(flatten)]
    pub grant: Grant,
    #[serde(default)]
    pub behavior: Behavior,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Within>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

impl Rule {
    pub fn new(grant: Grant, behavior: Behavior) -> Self {
        Self { grant, behavior, scope: None, expires_at: None, source: None }
    }

    pub fn loose(&self) -> bool {
        self.behavior != Behavior::Deny && self.grant.clone().tidy().is_some_and(|grant| grant.everything())
    }

    pub fn same(&self, other: &Self) -> bool {
        self.grant == other.grant && self.scope == other.scope
    }

    pub fn expired(&self, now: u64) -> bool {
        self.behavior == Behavior::Allow && self.expires_at.is_some_and(|at| at <= now)
    }

    pub fn active(&self, now: u64, reach: &Reach) -> bool {
        if self.behavior != Behavior::Allow {
            return true;
        }
        !self.expired(now) && self.scope.as_ref().is_none_or(|within| reach.holds(within))
    }

    pub fn kept(&self) -> bool {
        self.scope.is_none() || self.behavior != Behavior::Allow
    }
}

impl Grant {
    fn everything(&self) -> bool {
        match self {
            Self::Command(rule) => rule == "*",
            Self::Site(rule) => rule == "*" || rule.strip_prefix("*.").is_some_and(|parent| !parent.contains('.')),
            Self::Tool(_) => false,
        }
    }
}

impl From<Grant> for Rule {
    fn from(grant: Grant) -> Self {
        Self::new(grant, Behavior::Allow)
    }
}
