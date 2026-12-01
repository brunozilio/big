use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Opening {
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub application: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Opened {
    pub id: String,
    pub title: String,
    pub workflow: String,
}

pub trait Desk: Send + Sync {
    fn open(&self, asker: &str, session: &str, opening: &Opening) -> Result<Opened, String>;
}

#[derive(Clone)]
pub struct HostDesk(pub Arc<dyn Desk>);

impl std::fmt::Debug for HostDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostDesk")
    }
}

impl PartialEq for HostDesk {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
