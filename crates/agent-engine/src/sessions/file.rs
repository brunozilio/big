use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use domain::SessionId;
use domain::trace::HistoryStamp;
use platform::store::Document;
use platform::sync::Locked;

use super::appended::{self, Parsed};
use super::durable::{self, Counted, Digests, Persisted, Tail, Written};
use super::log::{self, Entry};
use super::place::scoped_as_written;
use super::{Hold, Sessions, scoped_id, seq};
use crate::checkpoints::{self, Checkpoint};
use crate::transcript::Message;

const CONVERSATION: &str = "jsonl";
const TRACE_BUFFERED_AT_MOST: usize = 256 * 1024;
const BEFORE_THE_LOG: &str = "json";
const CORRUPT: &str = "jsonl.corrupt";
const PARSED_AT_MOST: usize = 32;

#[derive(Debug)]
pub struct FileSessions {
    dir: PathBuf,
    persisted: Mutex<HashMap<String, Persisted>>,
    traced: Mutex<HashMap<String, String>>,
    parsed: Mutex<HashMap<String, Parsed>>,
    counted: Counted,
    notices: Mutex<Vec<String>>,
}

impl FileSessions {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            persisted: Mutex::default(),
            traced: Mutex::default(),
            parsed: Mutex::default(),
            counted: Counted::default(),
            notices: Mutex::default(),
        }
    }

    fn key(&self, cwd: &Path, id: &SessionId) -> SessionId {
        let current = scoped_id(cwd, id);
        let written = scoped_as_written(cwd, id);
        let here = |id: &SessionId| [CONVERSATION, BEFORE_THE_LOG].iter().any(|kind| self.path(id, kind).is_ok_and(|path| path.exists()));
        if written != current && !here(&current) && here(&written) { written } else { current }
    }

    fn path(&self, id: &SessionId, extension: &str) -> Result<PathBuf, String> {
        let safe = !id.0.is_empty() && id.0.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        safe.then(|| self.dir.join(format!("{}.{extension}", id.0))).ok_or_else(|| "invalid session id".into())
    }

    fn before_the_log(&self, id: &SessionId) -> Result<Option<Vec<Message>>, String> {
        read(&self.path(id, BEFORE_THE_LOG)?)?
            .map(|text| serde_json::from_str(&text).map_err(|e| format!("the saved conversation is invalid: {e}")))
            .transpose()
    }

    fn conversation(&self, id: &SessionId) -> Result<Option<Vec<Message>>, String> {
        let Some(text) = read(&self.path(id, CONVERSATION)?)? else {
            self.persisted.locked().remove(&id.0);
            return self.before_the_log(id);
        };
        let resumed = log::resume(&text);
        seq::follows(resumed.last_seq);
        self.set_aside(id, &resumed.skipped);
        let whole = (text.is_empty() || text.ends_with('\n'))
            && !text.contains(char::REPLACEMENT_CHARACTER)
            && resumed.skipped.is_empty();
        let mut persisted = self.persisted.locked();
        if whole {
            persisted.insert(id.0.clone(), Persisted::of(&resumed.history, text.len() as u64));
        } else {
            persisted.remove(&id.0);
        }
        Ok(Some(resumed.history))
    }

    fn keep(&self, id: &SessionId, history: &[Message], restart: bool) -> Result<(), String> {
        let path = self.path(id, CONVERSATION)?;
        let on_disk = durable::length(&path).map_err(|e| e.to_string())?;
        let known = self.persisted.locked().get(&id.0).copied().filter(|kept| Some(kept.bytes) == on_disk);
        let digests = Digests::of(history, known.map_or(history.len(), |kept| kept.messages));
        let entries = match known.filter(|kept| digests.start == Some(kept.digest)) {
            _ if restart => log::restarted(history),
            Some(kept) if kept.messages == history.len() => return Ok(()),
            Some(kept) => history[kept.messages..].iter().cloned().map(Entry::Message).collect(),
            None => {
                self.counted.reread();
                log::changes(&self.conversation(id)?.unwrap_or_default(), history)
            }
        };
        let tail = match self.persisted.locked().get(&id.0) {
            Some(kept) if Some(kept.bytes) == on_disk => Tail::KnownWhole,
            _ => Tail::Unknown,
        };
        let bytes = self.append(id, &entries, tail)?;
        let kept = Persisted { messages: history.len(), digest: digests.whole, bytes };
        self.persisted.locked().insert(id.0.clone(), kept);
        Ok(())
    }

    fn append(&self, id: &SessionId, entries: &[Entry], tail: Tail) -> Result<u64, String> {
        let path = self.path(id, CONVERSATION)?;
        let carried = if tail == Tail::Unknown && !path.exists() { self.before_the_log(id)? } else { None };
        let carried_entries: Vec<Entry> = carried.iter().flatten().cloned().map(Entry::Message).collect();
        let mut lines = String::new();
        for entry in &carried_entries {
            lines.push_str(&log::encoded(entry, seq::next())?);
        }
        lines.push_str(&self.traced.locked().remove(&id.0).unwrap_or_default());
        for entry in entries {
            lines.push_str(&log::encoded(entry, seq::next())?);
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let bytes = durable::append(&path, &lines, tail, &self.counted).map_err(|e| e.to_string())?;
        if carried.is_some() {
            std::fs::remove_file(self.path(id, BEFORE_THE_LOG)?).map_err(|e| e.to_string())?;
        }
        Ok(bytes)
    }

    fn trace(&self, id: &SessionId, entry: &Entry) -> Result<(), String> {
        let line = log::encoded(entry, seq::next())?;
        let full = {
            let mut traced = self.traced.locked();
            let waiting = traced.entry(id.0.clone()).or_default();
            waiting.push_str(&line);
            waiting.len() >= TRACE_BUFFERED_AT_MOST
        };
        if full { self.write_traced(id) } else { Ok(()) }
    }

    fn write_traced(&self, id: &SessionId) -> Result<(), String> {
        if self.traced.locked().get(&id.0).is_none_or(String::is_empty) {
            return Ok(());
        }
        let path = self.path(id, CONVERSATION)?;
        let on_disk = durable::length(&path).map_err(|e| e.to_string())?;
        let known = self.persisted.locked().get(&id.0).copied().filter(|kept| Some(kept.bytes) == on_disk);
        let tail = if known.is_some() { Tail::KnownWhole } else { Tail::Unknown };
        let bytes = self.append(id, &[], tail)?;
        if let Some(kept) = known {
            self.persisted.locked().insert(id.0.clone(), Persisted { bytes, ..kept });
        }
        Ok(())
    }

    fn flushed(&self, id: &SessionId) {
        if let Err(error) = self.write_traced(id) {
            tracing::warn!(%error, "the trace of this run could not be written");
        }
    }

    fn set_aside(&self, id: &SessionId, skipped: &[String]) {
        if skipped.is_empty() {
            return;
        }
        let Ok(path) = self.path(id, CORRUPT) else { return };
        let kept = Document::at(&path).leaving_no_lock_file().update_text(|text| {
            let fresh: Vec<&String> =
                skipped.iter().filter(|line| !text.lines().any(|kept| kept == line.as_str())).collect();
            for line in &fresh {
                text.push_str(line);
                text.push('\n');
            }
            fresh.len()
        });
        match kept {
            Ok(0) => {}
            Ok(count) => self.notices.locked().push(format!(
                "{count} line(s) of the saved conversation could not be read and were left out; they are kept in {}.",
                path.display()
            )),
            Err(error) => {
                tracing::warn!(%error, "a line of the saved conversation that does not parse was not kept aside")
            }
        }
    }

    fn side_file(&self, name: String) -> Document {
        Document::at(self.dir.join(name)).compact().leaving_no_lock_file()
    }

    fn read_json<T: serde::de::DeserializeOwned>(&self, name: String) -> Result<Option<T>, String> {
        self.side_file(name).read().map_err(|error| error.to_string())
    }

    fn write_json(&self, name: String, value: &impl serde::Serialize) -> Result<(), String> {
        self.side_file(name).write(value).map_err(|error| error.to_string())
    }
}

fn stamp_of(metadata: &std::fs::Metadata) -> HistoryStamp {
    let modified = metadata.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    let modified_ns = modified.map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX));
    HistoryStamp { bytes: metadata.len(), modified_ns }
}

fn read(path: &PathBuf) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("the saved conversation could not be read: {e}")),
    }
}

impl Sessions for FileSessions {
    fn written(&self) -> Written {
        self.counted.so_far()
    }

    fn entries(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Entry>, String> {
        let id = self.key(cwd, id);
        self.write_traced(&id)?;
        let kept = self.parsed.locked().remove(&id.0);
        match appended::read(&self.path(&id, CONVERSATION)?, kept)? {
            Some(reread) => {
                self.set_aside(&id, &reread.skipped);
                let mut parsed = self.parsed.locked();
                if parsed.len() >= PARSED_AT_MOST {
                    parsed.clear();
                }
                parsed.insert(id.0.clone(), reread.parsed);
                Ok(reread.entries)
            }
            None => Ok(self.before_the_log(&id)?.into_iter().flatten().map(Entry::Message).collect()),
        }
    }

    fn stamp(&self, cwd: &Path, id: &SessionId) -> Result<Option<HistoryStamp>, String> {
        let id = self.key(cwd, id);
        self.write_traced(&id)?;
        for extension in [CONVERSATION, BEFORE_THE_LOG] {
            match std::fs::metadata(self.path(&id, extension)?) {
                Ok(metadata) => return Ok(Some(stamp_of(&metadata))),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("the saved conversation could not be read: {error}")),
            }
        }
        Ok(None)
    }
    fn load_worktree(&self, cwd: &Path, id: &SessionId) -> Result<Option<crate::agent_runtime::WorktreeState>, String> {
        self.read_json(format!("worktree-{}.json", self.key(cwd, id).0))
    }
    fn save_worktree(
        &self,
        cwd: &Path,
        id: &SessionId,
        state: &crate::agent_runtime::WorktreeState,
    ) -> Result<(), String> {
        self.write_json(format!("worktree-{}.json", self.key(cwd, id).0), state)
    }
    fn forget_worktree(&self, cwd: &Path, id: &SessionId) -> Result<(), String> {
        let path = self.dir.join(format!("worktree-{}.json", self.key(cwd, id).0));
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }
    fn load_checkpoints(&self, cwd: &Path, id: &SessionId) -> Result<Vec<Checkpoint>, String> {
        Ok(self.read_json(format!("checkpoints-{}.json", self.key(cwd, id).0))?.unwrap_or_default())
    }
    fn save_checkpoints(&self, cwd: &Path, id: &SessionId, all: &[Checkpoint]) -> Result<(), String> {
        self.write_json(format!("checkpoints-{}.json", self.key(cwd, id).0), &all)
    }
    fn add_checkpoint(&self, cwd: &Path, id: &SessionId, checkpoint: Checkpoint) -> Result<(), String> {
        self.side_file(format!("checkpoints-{}.json", self.key(cwd, id).0))
            .update(|all: &mut Vec<Checkpoint>| checkpoints::put(all, checkpoint))
            .map_err(|error| error.to_string())
    }
    fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.locked())
    }
    fn load_snapshot(&self, cwd: &Path, id: &SessionId) -> Option<crate::prompt::Snapshot> {
        self.read_json(format!("snapshot-{}.json", self.key(cwd, id).0)).ok().flatten()
    }
    fn save_snapshot(&self, cwd: &Path, id: &SessionId, snapshot: &crate::prompt::Snapshot) -> Result<(), String> {
        self.write_json(format!("snapshot-{}.json", self.key(cwd, id).0), snapshot)
    }
    fn load_for(&self, cwd: &Path, id: &SessionId) -> Option<Vec<Message>> {
        self.load_for_checked(cwd, id).ok().flatten()
    }
    fn load_for_checked(&self, cwd: &Path, id: &SessionId) -> Result<Option<Vec<Message>>, String> {
        self.conversation(&self.key(cwd, id))
    }
    fn load(&self, id: &SessionId) -> Option<Vec<Message>> {
        self.conversation(id).ok().flatten()
    }
    fn save(&self, id: &SessionId, history: &[Message]) -> Result<(), String> {
        self.keep(id, history, false)
    }
    fn save_compacted(&self, cwd: &Path, id: &SessionId, history: &[Message]) -> Result<(), String> {
        self.keep(&self.key(cwd, id), history, true)
    }
    fn record(&self, cwd: &Path, id: &SessionId, entry: &Entry) -> Result<(), String> {
        let id = self.key(cwd, id);
        if !entry.is_conversation() {
            return self.trace(&id, entry);
        }
        self.persisted.locked().remove(&id.0);
        self.append(&id, std::slice::from_ref(entry), Tail::Unknown).map(|_| ())
    }
    fn flush_trace(&self, cwd: &Path, id: &SessionId) {
        self.flushed(&self.key(cwd, id));
    }
    fn end_trace(&self, cwd: &Path, id: &SessionId) {
        self.flushed(&self.key(cwd, id));
    }
    fn hold(&self, cwd: &Path, id: &SessionId) -> Result<Hold, String> {
        super::hold::take(&self.path(&self.key(cwd, id), "lock")?)
    }
    fn length(&self, cwd: &Path, id: &SessionId) -> Result<u64, String> {
        let id = self.key(cwd, id);
        self.write_traced(&id)?;
        Ok(durable::length(&self.path(&id, CONVERSATION)?).map_err(|e| e.to_string())?.unwrap_or(0))
    }
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "split_tests.rs"]
mod split_tests;

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod incremental_tests;
