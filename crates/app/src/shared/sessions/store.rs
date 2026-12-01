use std::path::Path;
use std::sync::atomic::Ordering;

use agent_engine::agent_runtime::WorktreeState;
use agent_engine::checkpoints::Checkpoint;
use agent_engine::prompt::Snapshot;
use agent_engine::sessions::{Digests, Entry, Hold, Sessions, Written, log};
use agent_engine::transcript::Message;
use domain::SessionId;
use domain::trace::HistoryStamp;
use platform::sync::Locked;

use super::rows::{self, Head, Line, Named};
use super::{DbSessions, Persisted, SEEN_AT_MOST, Seen, failed};

const WORKTREE: &str = "session worktrees";
const SNAPSHOT: &str = "session snapshots";

#[derive(serde::Serialize, serde::Deserialize)]
struct KeptWorktree {
    cwd: String,
    root: String,
    base_commit: String,
}

fn lines_of(entries: &[Entry]) -> Result<Vec<Line>, String> {
    entries.iter().map(Line::of).collect()
}

fn unwritable(error: String) -> database::Error {
    database::Error::decode(error)
}

impl DbSessions {
    fn conversation(&self, named: &Named) -> Result<Option<Vec<Message>>, String> {
        let read = self.db.read(|conn| {
            let Some(head) = rows::head(conn, &named.session)? else { return Ok(None) };
            Ok(Some((head, rows::spoken(conn, &named.session)?)))
        });
        let Some((head, spoken)) = read.map_err(failed)? else { return Ok(None) };
        self.left_out(spoken.skipped);
        if spoken.skipped == 0 {
            self.keep_persisted(&named.session, &spoken.history, head);
        }
        Ok(Some(spoken.history))
    }

    fn left_out(&self, skipped: usize) {
        if skipped > 0 {
            self.notices
                .locked()
                .push(format!("{skipped} line(s) of the saved conversation could not be read and were left out."));
        }
    }

    fn keep_persisted(&self, session: &str, history: &[Message], head: Head) {
        let digest = Digests::of(history, history.len()).whole;
        let kept = Persisted { messages: history.len(), digest, talk: head.talk };
        self.persisted.locked().insert(session.to_owned(), kept);
    }

    fn keep(&self, named: &Named, history: &[Message], restart: bool) -> Result<(), String> {
        let known = self.persisted.locked().get(&named.session).copied();
        let digests = Digests::of(history, known.map_or(history.len(), |kept| kept.messages));
        let known = known.filter(|kept| digests.start == Some(kept.digest));
        if !restart && let Some(kept) = known.filter(|kept| kept.messages == history.len()) {
            return self.kept_already(named, kept, history);
        }
        let added = |from: usize| -> Vec<Entry> { history[from..].iter().cloned().map(Entry::Message).collect() };
        let appended = self.appended(named, |conn, head| {
            let entries = match known.filter(|kept| kept.talk == head.talk) {
                _ if restart => log::restarted(history),
                Some(kept) => added(kept.messages),
                None => {
                    self.counted.rereads.fetch_add(1, Ordering::Relaxed);
                    log::changes(&rows::spoken(conn, &named.session)?.history, history)
                }
            };
            lines_of(&entries).map_err(unwritable)
        })?;
        if let Some(head) = appended {
            let kept = Persisted { messages: history.len(), digest: digests.whole, talk: head.talk };
            self.persisted.locked().insert(named.session.clone(), kept);
        }
        Ok(())
    }

    fn kept_already(&self, named: &Named, kept: Persisted, history: &[Message]) -> Result<(), String> {
        let head = self.db.read(|conn| rows::head(conn, &named.session)).map_err(failed)?;
        if head.is_some_and(|head| head.talk == kept.talk) {
            return Ok(());
        }
        self.persisted.locked().remove(&named.session);
        self.keep(named, history, false)
    }

    fn seen(&self, named: &Named) -> Result<Vec<Entry>, String> {
        let mut seen = self.seen.locked().remove(&named.session).unwrap_or_default();
        let from = seen.last;
        let read = self.db.read(|conn| {
            let mut fresh = Vec::new();
            let mut bytes = 0;
            let last = rows::shown_after(conn, &named.session, from, &mut |entry, size| {
                fresh.push(entry);
                bytes += size;
            })?;
            Ok((last, fresh, bytes))
        });
        let (last, fresh, bytes) = read.map_err(failed)?;
        seen.last = last;
        seen.bytes += bytes;
        seen.entries.extend(fresh);
        let entries = seen.entries.clone();
        let mut kept = self.seen.locked();
        let held: usize = kept.values().map(|one: &Seen| one.bytes).sum();
        if held + seen.bytes > SEEN_AT_MOST {
            kept.clear();
        }
        if seen.bytes <= SEEN_AT_MOST {
            kept.insert(named.session.clone(), seen);
        }
        Ok(entries)
    }
}

impl Sessions for DbSessions {
    fn load(&self, id: &SessionId) -> Option<Vec<Message>> {
        self.load_for(Path::new(""), id)
    }

    fn save(&self, id: &SessionId, history: &[Message]) -> Result<(), String> {
        self.save_for(Path::new(""), id, history)
    }

    fn load_for(&self, cwd: &Path, id: &SessionId) -> Option<Vec<Message>> {
        self.load_for_checked(cwd, id).ok().flatten()
    }

    fn load_for_checked(&self, cwd: &Path, id: &SessionId) -> Result<Option<Vec<Message>>, String> {
        let named = self.named(cwd, id)?;
        self.conversation(&named)
    }

    fn save_for(&self, cwd: &Path, id: &SessionId, history: &[Message]) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.keep(&named, history, false)
    }

    fn save_compacted(&self, cwd: &Path, id: &SessionId, history: &[Message]) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.keep(&named, history, true)
    }

    fn record(&self, cwd: &Path, id: &SessionId, entry: &Entry) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        if !entry.is_conversation() {
            return self.trace(&named, entry);
        }
        self.persisted.locked().remove(&named.session);
        let lines = lines_of(std::slice::from_ref(entry))?;
        self.appended(&named, |_, _| Ok(lines)).map(|_| ())
    }

    fn flush_trace(&self, cwd: &Path, id: &SessionId) {
        self.flushed(cwd, id);
    }

    fn end_trace(&self, cwd: &Path, id: &SessionId) {
        self.flushed(cwd, id);
    }

    fn hold(&self, cwd: &Path, id: &SessionId) -> Result<Hold, String> {
        let named = self.named(cwd, id)?;
        self.held(&named)
    }

    fn hold_new(&self, cwd: &Path, id: &SessionId) -> Result<Hold, String> {
        self.hold(cwd, id)
    }

    fn length(&self, cwd: &Path, id: &SessionId) -> Result<u64, String> {
        let named = self.named(cwd, id)?;
        self.write_traced(&named)?;
        let head = self.db.read(|conn| rows::head(conn, &named.session)).map_err(failed)?;
        Ok(head.map_or(0, |head| u64::try_from(head.last).unwrap_or(0)))
    }

    fn entries(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Entry>, String> {
        let named = self.named(cwd, id)?;
        self.write_traced(&named)?;
        let (entries, skipped) = self.db.read(|conn| rows::every(conn, &named.session)).map_err(failed)?;
        self.left_out(skipped);
        Ok(entries)
    }

    fn shown(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Entry>, String> {
        let named = self.named(cwd, id)?;
        self.write_traced(&named)?;
        self.seen(&named)
    }

    fn stamp(&self, cwd: &Path, id: &SessionId) -> Result<Option<HistoryStamp>, String> {
        let named = self.named(cwd, id)?;
        self.write_traced(&named)?;
        let head = self.db.read(|conn| rows::head(conn, &named.session)).map_err(failed)?;
        Ok(head.map(|head| HistoryStamp { bytes: u64::try_from(head.last).unwrap_or(0), modified_ns: 0 }))
    }

    fn written(&self) -> Written {
        let counted = &self.counted;
        Written {
            appends: counted.appends.load(Ordering::Relaxed),
            bytes: counted.bytes.load(Ordering::Relaxed),
            syncs: counted.appends.load(Ordering::Relaxed),
            rereads: counted.rereads.load(Ordering::Relaxed),
        }
    }

    fn load_worktree(&self, cwd: &Path, id: &SessionId) -> Result<Option<WorktreeState>, String> {
        let named = self.named(cwd, id)?;
        let kept: Option<KeptWorktree> = self.documents.read(WORKTREE, &named.session)?;
        Ok(kept.map(|kept| WorktreeState {
            cwd: self.places.folder(&kept.cwd),
            root: self.places.folder(&kept.root),
            base_commit: kept.base_commit,
        }))
    }

    fn save_worktree(&self, cwd: &Path, id: &SessionId, state: &WorktreeState) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        let kept = KeptWorktree {
            cwd: self.places.key(&state.cwd),
            root: self.places.key(&state.root),
            base_commit: state.base_commit.clone(),
        };
        self.documents.write(WORKTREE, &named.session, &kept)
    }

    fn forget_worktree(&self, cwd: &Path, id: &SessionId) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.documents.remove(WORKTREE, &named.session)
    }

    fn load_snapshot(&self, cwd: &Path, id: &SessionId) -> Option<Snapshot> {
        let named = self.named(cwd, id).ok()?;
        self.documents
            .read(SNAPSHOT, &named.session)
            .inspect_err(|error| tracing::warn!(%error, "the session's prompt snapshot could not be read"))
            .ok()
            .flatten()
    }

    fn save_snapshot(&self, cwd: &Path, id: &SessionId, snapshot: &Snapshot) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.documents.write(SNAPSHOT, &named.session, snapshot)
    }

    fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.locked())
    }

    fn load_checkpoints(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Checkpoint>, String> {
        let named = self.named(cwd, id)?;
        self.checkpoints(&named, cwd)
    }

    fn save_checkpoints(&self, cwd: &Path, id: &SessionId, all: &[Checkpoint]) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.replace_checkpoints(&named, cwd, all)
    }

    fn add_checkpoint(&self, cwd: &Path, id: &SessionId, checkpoint: Checkpoint) -> Result<(), String> {
        let named = self.named(cwd, id)?;
        self.put_checkpoint(&named, cwd, &checkpoint)
    }

    fn checkpoint_count(&self, cwd: &Path, id: &SessionId) -> Result<usize, String> {
        let named = self.named(cwd, id)?;
        self.count_checkpoints(&named)
    }
}
