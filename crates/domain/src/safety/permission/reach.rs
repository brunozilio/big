use serde::{Deserialize, Serialize};

use super::Scope;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Within {
    Session(String),
    Item(String),
    Workflow(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    pub session: Option<String>,
    pub item: Option<String>,
    pub workflow: Option<String>,
}

impl Reach {
    pub fn session(id: &str) -> Self {
        Self { session: Some(id.to_owned()), ..Self::default() }
    }

    pub fn holds(&self, within: &Within) -> bool {
        let (wanted, here) = match within {
            Within::Session(id) => (id, &self.session),
            Within::Item(id) => (id, &self.item),
            Within::Workflow(id) => (id, &self.workflow),
        };
        here.as_ref() == Some(wanted)
    }

    pub fn within(&self, scope: Scope) -> Option<Within> {
        match scope {
            Scope::Session => self.session.clone().map(Within::Session),
            Scope::Item => self.item.clone().map(Within::Item),
            Scope::Workflow => self.workflow.clone().map(Within::Workflow),
            Scope::Once | Scope::Turn | Scope::Always => None,
        }
    }
}
