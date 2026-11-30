use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Local {
    pub key: String,
    pub name: String,
    pub detail: String,
    pub state: String,
    pub reason: Option<String>,
    pub received: u64,
    pub total: Option<u64>,
    pub bytes: Option<u64>,
    pub run: Option<String>,
}
