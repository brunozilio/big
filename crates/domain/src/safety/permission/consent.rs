use serde::{Deserialize, Serialize};

use super::Standing;
use super::policy::Lasting;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Once,
    Turn,
    Session,
    Item,
    Workflow,
    Always,
}

impl Scope {
    pub fn word(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Turn => "turn",
            Self::Session => "session",
            Self::Item => "item",
            Self::Workflow => "workflow",
            Self::Always => "always",
        }
    }

    pub fn named(word: &str) -> Option<Self> {
        [Self::Once, Self::Turn, Self::Session, Self::Item, Self::Workflow, Self::Always]
            .into_iter()
            .find(|scope| scope.word() == word.trim())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consent {
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u64>,
}

impl Consent {
    pub fn to(scope: Scope) -> Self {
        Self { scope, ttl: None }
    }

    pub fn lasting(self, offer: &Offer) -> Option<u64> {
        let most = offer.ttl.filter(|_| self.scope == Scope::Always);
        match (self.ttl, most) {
            (Some(asked), Some(most)) => Some(asked.min(most)),
            (asked, most) => asked.or(most),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Offer {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<Scope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u64>,
}

impl Offer {
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    pub fn widest(&self) -> Option<Scope> {
        self.scopes.iter().copied().max()
    }

    pub fn takes(&self, consent: Consent) -> Option<Consent> {
        self.scopes.contains(&consent.scope).then_some(consent)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    pub standing: Standing,
    pub rememberable: bool,
    pub free_text: bool,
    pub listed: bool,
}

pub fn offered(asked: Asked, always: Lasting) -> Offer {
    if !asked.rememberable {
        return Offer::default();
    }
    let scopes = match (asked.standing, asked.listed) {
        (Standing::Reads | Standing::ReadsOutside, _) => vec![Scope::Turn],
        (Standing::Acts, true) if asked.free_text || always == Lasting::Refused => vec![Scope::Session],
        (Standing::Acts, true) => vec![Scope::Session, Scope::Always],
        (Standing::Acts, false) => vec![Scope::Turn],
        (Standing::Edits | Standing::EditsGuarded, _) => Vec::new(),
    };
    let ttl = match always {
        Lasting::For(seconds) if scopes.contains(&Scope::Always) => Some(seconds),
        _ => None,
    };
    Offer { scopes, ttl }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Approval,
    Settings,
    Defaults,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub via: Via,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

impl Source {
    pub fn new(via: Via, at: u64) -> Self {
        Self { via, at, session: None }
    }
}

#[cfg(test)]
#[path = "consent_tests.rs"]
mod tests;
