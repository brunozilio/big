mod envelope;
mod lattice;
mod mark;
mod session;
mod two;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use envelope::{TAG, envelope};
pub use lattice::{Levels, Mode, Pairing};
pub use mark::{Mark, Sink};
pub use session::{Exposure, Hold, SessionReads, exposure, install_exposure, joined, unknown};
pub use two::{Held, Next};

use crate::workflow::WorkItem;

pub const READ: &str = "read";

pub type Reads = std::sync::Arc<std::sync::Mutex<Vec<Read>>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trust {
    UserAuthored,
    External,
    #[default]
    System,
}

impl Trust {
    pub fn word(self) -> &'static str {
        match self {
            Self::UserAuthored => "user-authored",
            Self::External => "external",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    pub source: String,
    pub trust: Trust,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default)]
    pub acted: bool,
}

impl Read {
    pub fn new(source: impl Into<String>, trust: Trust, label: Option<String>) -> Self {
        let label = label.map(|label| label.trim().to_owned()).filter(|label| !label.is_empty());
        Self { source: source.into(), trust, label, sensitive: false, acted: false }
    }

    pub fn exposed(self, sensitive: bool, acted: bool) -> Self {
        Self { sensitive: self.sensitive || sensitive, acted: self.acted || acted, ..self }
    }

    pub fn progress(&self) -> Value {
        serde_json::json!({ READ: self })
    }
}

pub const PAIRED: &str = "two";
pub const APPROVED: &str = "approved";

pub fn pairing_approval() -> Value {
    serde_json::json!({ PAIRED: APPROVED })
}

pub fn pairing_approved(item: &WorkItem) -> bool {
    item.effects.values().any(|entry| entry.progress.get(PAIRED).and_then(Value::as_str) == Some(APPROVED))
}

pub fn reads(item: &WorkItem) -> Vec<Read> {
    item.effects
        .values()
        .filter_map(|entry| serde_json::from_value::<Read>(entry.progress.get(READ)?.clone()).ok())
        .collect()
}

#[cfg(test)]
mod tests;
