#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;

use std::path::Path;

use domain::SessionId;
use domain::trace::HistoryStamp;

use crate::checkpoints::Checkpoint;
use crate::transcript::Message;

pub trait Sessions: Send + Sync {
    fn load(&self, id: &SessionId) -> Option<Vec<Message>>;
    fn save(&self, id: &SessionId, history: &[Message]) -> Result<(), String>;
    fn load_worktree(
        &self,
        _cwd: &Path,
        _id: &SessionId,
    ) -> Result<Option<crate::agent_runtime::WorktreeState>, String> {
        Ok(None)
    }
    fn save_worktree(
        &self,
        _cwd: &Path,
        _id: &SessionId,
        _state: &crate::agent_runtime::WorktreeState,
    ) -> Result<(), String> {
        Err("session store does not support persistent worktrees".into())
    }
    fn forget_worktree(&self, _cwd: &Path, _id: &SessionId) -> Result<(), String> {
        Ok(())
    }
    fn load_for(&self, cwd: &Path, id: &SessionId) -> Option<Vec<Message>> {
        self.load(&scoped_id(cwd, id))
    }
    fn record(&self, _cwd: &Path, _id: &SessionId, _entry: &Entry) -> Result<(), String> {
        Ok(())
    }
    fn flush_trace(&self, _cwd: &Path, _id: &SessionId) {}
    fn end_trace(&self, _cwd: &Path, _id: &SessionId) {}
    fn hold(&self, _cwd: &Path, _id: &SessionId) -> Result<Hold, String> {
        Ok(Hold::none())
    }
    fn length(&self, _cwd: &Path, _id: &SessionId) -> Result<u64, String> {
        Ok(0)
    }
    fn hold_new(&self, _cwd: &Path, _id: &SessionId) -> Result<Hold, String> {
        Ok(Hold::none())
    }
    fn entries(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Entry>, String> {
        Ok(self.load_for_checked(cwd, id)?.into_iter().flatten().map(Entry::Message).collect())
    }
    fn shown(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Entry>, String> {
        self.entries(cwd, id)
    }
    fn stamp(&self, _cwd: &Path, _id: &SessionId) -> Result<Option<HistoryStamp>, String> {
        Ok(None)
    }
    fn written(&self) -> Written {
        Written::default()
    }
    fn load_for_checked(&self, cwd: &Path, id: &SessionId) -> Result<Option<Vec<Message>>, String> {
        Ok(self.load_for(cwd, id))
    }
    fn save_for(&self, cwd: &Path, id: &SessionId, history: &[Message]) -> Result<(), String> {
        self.save(&scoped_id(cwd, id), history)
    }
    fn save_compacted(&self, cwd: &Path, id: &SessionId, history: &[Message]) -> Result<(), String> {
        self.save_for(cwd, id, history)
    }
    fn load_checkpoints(&self, _cwd: &Path, _id: &SessionId) -> Result<Vec<Checkpoint>, String> {
        Ok(Vec::new())
    }
    fn save_checkpoints(&self, _cwd: &Path, _id: &SessionId, _all: &[Checkpoint]) -> Result<(), String> {
        Ok(())
    }
    fn add_checkpoint(&self, cwd: &Path, id: &SessionId, checkpoint: Checkpoint) -> Result<(), String> {
        let mut all = self.load_checkpoints(cwd, id)?;
        crate::checkpoints::put(&mut all, checkpoint);
        self.save_checkpoints(cwd, id, &all)
    }
    fn checkpoint_count(&self, cwd: &Path, id: &SessionId) -> Result<usize, String> {
        Ok(self.load_checkpoints(cwd, id)?.len())
    }
    fn load_snapshot(&self, _cwd: &Path, _id: &SessionId) -> Option<crate::prompt::Snapshot> {
        None
    }
    fn take_notices(&self) -> Vec<String> {
        Vec::new()
    }
    fn save_snapshot(&self, _cwd: &Path, _id: &SessionId, _snapshot: &crate::prompt::Snapshot) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct InMemorySessions {
    kept: Mutex<HashMap<SessionId, Vec<Message>>>,
    worktrees: Mutex<HashMap<SessionId, crate::agent_runtime::WorktreeState>>,
    checkpoints: Mutex<HashMap<SessionId, Vec<Checkpoint>>>,
    snapshots: Mutex<HashMap<SessionId, crate::prompt::Snapshot>>,
}

#[cfg(any(test, feature = "test-support"))]
impl Sessions for InMemorySessions {
    fn load_snapshot(&self, cwd: &Path, id: &SessionId) -> Option<crate::prompt::Snapshot> {
        self.snapshots.lock().ok()?.get(&scoped_id(cwd, id)).cloned()
    }
    fn save_snapshot(&self, cwd: &Path, id: &SessionId, snapshot: &crate::prompt::Snapshot) -> Result<(), String> {
        self.snapshots.lock().map_err(|_| "snapshots unavailable")?.insert(scoped_id(cwd, id), snapshot.clone());
        Ok(())
    }
    fn load_checkpoints(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Checkpoint>, String> {
        let kept = self.checkpoints.lock().map_err(|_| "checkpoints unavailable")?;
        Ok(kept.get(&scoped_id(cwd, id)).cloned().unwrap_or_default())
    }
    fn save_checkpoints(&self, cwd: &Path, id: &SessionId, all: &[Checkpoint]) -> Result<(), String> {
        self.checkpoints.lock().map_err(|_| "checkpoints unavailable")?.insert(scoped_id(cwd, id), all.to_vec());
        Ok(())
    }
    fn load_worktree(&self, cwd: &Path, id: &SessionId) -> Result<Option<crate::agent_runtime::WorktreeState>, String> {
        Ok(self.worktrees.lock().map_err(|_| "worktree store unavailable")?.get(&scoped_id(cwd, id)).cloned())
    }
    fn save_worktree(
        &self,
        cwd: &Path,
        id: &SessionId,
        state: &crate::agent_runtime::WorktreeState,
    ) -> Result<(), String> {
        self.worktrees.lock().map_err(|_| "worktree store unavailable")?.insert(scoped_id(cwd, id), state.clone());
        Ok(())
    }
    fn forget_worktree(&self, cwd: &Path, id: &SessionId) -> Result<(), String> {
        self.worktrees.lock().map_err(|_| "worktree store unavailable")?.remove(&scoped_id(cwd, id));
        Ok(())
    }
    fn load(&self, id: &SessionId) -> Option<Vec<Message>> {
        self.kept.lock().ok()?.get(id).cloned()
    }

    fn save(&self, id: &SessionId, history: &[Message]) -> Result<(), String> {
        let mut kept = self.kept.lock().map_err(|_| "the sessions are unavailable")?;
        kept.insert(id.clone(), history.to_vec());
        Ok(())
    }
}

mod appended;
mod durable;
mod file;
mod hold;
pub mod log;
mod place;
mod records;
mod repair;
mod seq;
mod told;

pub use durable::{Digests, Written};
pub use file::FileSessions;
pub use hold::{ANSWERING_ELSEWHERE, Hold, Loss};
pub use log::Entry;
pub use place::{Places, scoped_id};
pub use records::records;
pub use repair::{INTERRUPTED, repaired};
pub use told::{Prompt, Said, Told};

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_session_saved_before_the_owner_was_removed_keeps_its_file_name() {
        const KEPT_AS: &str = "4ba81e1fb4259d80e1a25cbef34478b60acc9b4ba1bb667f76c1fea65b3d584b";
        let cwd = std::path::PathBuf::from("/anchor-never-there/project");
        let id = SessionId("anchor-session".into());
        assert_eq!(scoped_id(&cwd, &id).0, KEPT_AS);
        let dir = tempfile::tempdir().expect("dir");
        FileSessions::new(dir.path()).save_for(&cwd, &id, &[]).expect("save");
        assert!(dir.path().join(format!("{KEPT_AS}.jsonl")).is_file());
    }
}
