use std::path::Path;
use std::sync::Arc;

use domain::said::Said;
use domain::task_board::Board;

pub type BoardChange<'a> = dyn FnMut(&mut Board) -> Result<(), String> + 'a;

pub trait Boards: Send + Sync {
    fn change(&self, list: &str, change: &mut BoardChange<'_>) -> Result<(), String>;
}

pub trait AgentFolders: Send + Sync {
    fn open(&self, owner: &str, agent: &str) -> Result<Arc<dyn AgentFolder>, String>;
}

pub trait AgentFolder: Send + Sync {
    fn dir(&self) -> &Path;
}

pub trait Spoken: Send + Sync {
    fn keep(&self, session: &str, said: &Said) -> Result<(), String>;
    fn waiting(&self, session: &str) -> Result<Vec<Said>, String>;
    fn heard(&self, session: &str, ids: &[String]) -> Result<(), String>;
}

#[derive(Clone)]
pub struct HostSpoken(pub Arc<dyn Spoken>);

impl std::fmt::Debug for HostSpoken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostSpoken")
    }
}

#[derive(Clone)]
pub struct HostBoards(pub Arc<dyn Boards>);

#[derive(Clone)]
pub struct HostFolders(pub Arc<dyn AgentFolders>);

#[derive(Clone)]
pub struct HeldFolder(pub Arc<dyn AgentFolder>);

impl std::fmt::Debug for HostBoards {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostBoards")
    }
}

impl std::fmt::Debug for HostFolders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostFolders")
    }
}

impl std::fmt::Debug for HeldFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HeldFolder").field(&self.0.dir()).finish()
    }
}
