mod shelf;

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;

pub use shelf::{Kept, Named, Shelf, Sees, folded, hits_in, read_of, words_of};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub holds: String,
    pub exists: bool,
}

impl Place {
    pub fn new(name: &str, path: PathBuf, holds: &str) -> Self {
        let exists = path.exists();
        Self { name: name.to_owned(), path, holds: holds.to_owned(), exists }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub cwd: Option<String>,
    pub since_ms: Option<u64>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub session: String,
    pub kept_in: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    #[serde(flatten)]
    pub session: Session,
    pub role: &'static str,
    pub at_ms: Option<u64>,
    pub turn: Option<usize>,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Turn {
    pub turn: usize,
    pub role: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Read {
    #[serde(flatten)]
    pub session: Session,
    pub total: usize,
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reader {
    pub owner: Option<String>,
    pub application: Option<String>,
}

pub trait History: Send + Sync {
    fn places(&self, reader: &Reader) -> Vec<Place>;
    fn sessions(&self, reader: &Reader, query: &Query) -> Result<Vec<Session>, String>;
    fn search(&self, reader: &Reader, query: &Query) -> Result<Vec<Hit>, String>;
    fn read(&self, reader: &Reader, session: &str, from: usize, count: usize) -> Result<Read, String>;
}

#[derive(Clone)]
pub struct HostHistory {
    pub kept: Arc<dyn History>,
    pub reader: Reader,
}

impl HostHistory {
    pub fn new(kept: Arc<dyn History>) -> Self {
        Self { kept, reader: Reader::default() }
    }

    #[must_use]
    pub fn read_by(&self, request: &domain::PromptRequest) -> Self {
        let host = &request.host;
        let reader = Reader { owner: host.owner.clone(), application: host.application.clone() };
        Self { kept: Arc::clone(&self.kept), reader }
    }
}

impl std::fmt::Debug for HostHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostHistory")
    }
}
