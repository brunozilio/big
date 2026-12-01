use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct Services {
    pub network: Option<Network>,
    pub plugins: Option<Arc<crate::plugins::Session>>,
    pub files: Option<Arc<crate::checkpoints::FileHistory>>,
    pub deferred: Option<Arc<crate::tools::tool_search::Deferred>>,
    pub late: Option<Arc<crate::tools::late::LateTools>>,
    pub search: Option<WebSearcher>,
    pub launch: super::Launch,
    pub mcp: Vec<Arc<crate::mcp::McpServer>>,
    pub output_schema: Option<serde_json::Value>,
    pub objects: Option<objects::Objects>,
    pub attached: Attached,
    pub pointers: Option<ContextPointers>,
    pub history: Option<crate::history::HostHistory>,
    pub boards: Option<crate::tools::kept::HostBoards>,
    pub folders: Option<crate::tools::kept::HostFolders>,
    pub spoken: Option<crate::tools::kept::HostSpoken>,
    pub ledger: Option<domain::workflow::ledger::HostLedger>,
    pub desk: Option<domain::workflow::desk::HostDesk>,
    pub mail: Option<crate::tools::mail::Mailbox>,
}

#[derive(Debug, Clone, Default)]
pub struct Attached(Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>);

impl Attached {
    pub fn add<'a>(&self, folders: impl Iterator<Item = &'a std::path::Path>) {
        let mut kept = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for folder in folders {
            if !kept.iter().any(|known| known == folder) {
                kept.push(folder.to_path_buf());
            }
        }
    }

    pub fn folders(&self) -> Vec<std::path::PathBuf> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

pub trait Pointers: Send + Sync {
    fn pointers(&self, project: &std::path::Path, prompt: &str) -> Option<String>;
}

#[derive(Clone)]
pub struct ContextPointers(pub Arc<dyn Pointers>);

impl ContextPointers {
    pub fn for_task(&self, project: &std::path::Path, task: &str) -> Option<String> {
        self.0.pointers(project, task).map(|map| map.trim().to_owned()).filter(|map| !map.is_empty())
    }
}

impl std::fmt::Debug for ContextPointers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ContextPointers")
    }
}

#[derive(Clone)]
pub struct WebSearcher(pub Arc<dyn crate::model::Searcher>);

impl std::fmt::Debug for WebSearcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WebSearcher")
    }
}

#[derive(Clone)]
pub struct Network(pub Arc<dyn crate::model::http::Http>);

impl std::fmt::Debug for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Network")
    }
}
