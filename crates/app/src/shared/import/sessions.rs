use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use agent_engine::agent_runtime::WorktreeState;
use agent_engine::checkpoints::Checkpoint;
use agent_engine::prompt::Snapshot;
use agent_engine::sessions::{Entry, Sessions, log, scoped_id};
use agent_engine::transcript::Message;
use database::{Conn, args};
use domain::{EngineEvent, SessionId};

use super::{OwnerOf, Shared, done, mark};
use crate::data_root::DataRoot;
use crate::shared::sessions::DbSessions;
use crate::shared::sessions::rows::{self, Head, Line, Named};

const WRITTEN_AT_ONCE: usize = 400;

struct Kept {
    stem: String,
    dir: PathBuf,
}

impl Kept {
    fn file(&self, name: &str) -> Option<PathBuf> {
        Some(self.dir.join(name)).filter(|path| path.is_file())
    }

    fn logs(&self) -> Vec<PathBuf> {
        [format!("{}.trace.jsonl", self.stem), format!("{}.jsonl", self.stem)]
            .iter()
            .filter_map(|name| self.file(name))
            .collect()
    }

    fn saved(&self) -> Option<PathBuf> {
        self.file(&format!("{}.json", self.stem))
    }

    fn side<T: serde::de::DeserializeOwned>(&self, kind: &str) -> Option<T> {
        let path = self.file(&format!("{kind}-{}.json", self.stem))?;
        let read = std::fs::read(&path).map_err(|error| error.to_string());
        read.and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
            .inspect_err(|error| tracing::warn!(%error, path = %path.display(), "a session's file was not imported"))
            .ok()
    }

    fn touched(&self) -> i64 {
        let files = self.logs().into_iter().chain(self.saved());
        let at = files.filter_map(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok()).max();
        let since = at.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        since.and_then(|since| i64::try_from(since.as_millis()).ok()).unwrap_or(0)
    }
}

fn hashed(stem: &str) -> bool {
    stem.len() == 64 && stem.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn kept_in(dir: &Path) -> Vec<Kept> {
    let mut stems = BTreeSet::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(stem) = [".trace.jsonl", ".jsonl", ".json"].iter().find_map(|end| name.strip_suffix(end))
            && hashed(stem)
        {
            stems.insert(stem.to_owned());
        }
    }
    stems.into_iter().map(|stem| Kept { stem, dir: dir.to_path_buf() }).collect()
}

fn listed(shared: &Shared) -> Result<HashMap<String, (PathBuf, SessionId)>, String> {
    let rows = shared.db.read(|conn| {
        conn.query("SELECT session, cwd FROM sessions", &[])?
            .iter()
            .map(|row| Ok((SessionId(row.get(0)?), PathBuf::from(row.get::<String>(1)?))))
            .collect::<database::Result<Vec<(SessionId, PathBuf)>>>()
    });
    let rows = rows.map_err(|error| error.to_string())?;
    Ok(rows.into_iter().map(|(id, cwd)| (scoped_id(&cwd, &id).0, (cwd, id))).collect())
}

pub(super) fn conversations(root: &DataRoot, shared: &Shared, owner_of: &OwnerOf<'_>) -> Result<(), String> {
    let dirs: Vec<PathBuf> =
        std::iter::once(root.sessions()).chain(root.former().into_iter().map(|(_, _, sessions)| sessions)).collect();
    let store = DbSessions::on(shared);
    let mut known = None;
    let mut imported = 0;
    for kept in dirs.iter().flat_map(|dir| kept_in(dir)) {
        let name = format!("session/{}", kept.stem);
        if done(&shared.db, &name)? {
            continue;
        }
        let listed = match known.take() {
            Some(listed) => listed,
            None => listed(shared)?,
        };
        conversation(&kept, &name, &listed, shared, &store, owner_of)
            .map_err(|error| format!("the conversation {} could not be imported: {error}", kept.stem))?;
        known = Some(listed);
        imported += 1;
    }
    if imported > 0 {
        tracing::info!(imported, "the conversations kept on this machine were imported");
    }
    Ok(())
}

fn each_entry(path: &Path, see: &mut dyn FnMut(Entry) -> Result<(), String>) -> Result<(), String> {
    let mut lines = BufReader::new(File::open(path).map_err(|error| error.to_string())?);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if lines.read_until(b'\n', &mut bytes).map_err(|error| error.to_string())? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        match log::decoded(line.trim()) {
            Ok(entry) => see(entry)?,
            Err(error) => tracing::warn!(%error, path = %path.display(), "a line that does not parse was not imported"),
        }
    }
}

fn told_by_itself(kept: &Kept) -> Result<(Option<SessionId>, Option<PathBuf>), String> {
    let (mut id, mut cwd) = (None, None);
    for path in kept.logs() {
        each_entry(&path, &mut |entry| {
            match entry {
                Entry::Event { event: EngineEvent::SessionStarted(session), .. } => id = id.take().or(Some(session)),
                Entry::Opened { run, .. } if !run.cwd.is_empty() => {
                    cwd = cwd.take().or(Some(PathBuf::from(run.cwd)));
                }
                _ => {}
            }
            Ok(())
        })?;
    }
    Ok((id, cwd))
}

fn identity(
    kept: &Kept,
    listed: &HashMap<String, (PathBuf, SessionId)>,
    shared: &Shared,
) -> Result<(Named, PathBuf), String> {
    let (cwd, id) = match listed.get(&kept.stem) {
        Some((cwd, id)) => (cwd.clone(), Some(id.clone())),
        None => {
            let (id, cwd) = told_by_itself(kept)?;
            (cwd.unwrap_or_default(), id)
        }
    };
    let taken = |session: &str| {
        let sql = "SELECT COUNT(*) FROM session_logs WHERE session = ?1 AND (former IS NULL OR former <> ?2)";
        let found = shared.db.read(|conn| conn.one::<i64>(sql, args![session, kept.stem]));
        found.map(|found| found.unwrap_or(0) > 0).map_err(|error| error.to_string())
    };
    let session = match id {
        Some(id) if !taken(&id.0)? => id.0,
        _ => format!("scoped:{}", kept.stem),
    };
    let place = shared.places.key(&cwd);
    Ok((Named { session, former: Some(kept.stem.clone()), place }, cwd))
}

fn conversation(
    kept: &Kept,
    name: &str,
    listed: &HashMap<String, (PathBuf, SessionId)>,
    shared: &Shared,
    store: &DbSessions,
    owner_of: &OwnerOf<'_>,
) -> Result<(), String> {
    let (named, cwd) = identity(kept, listed, shared)?;
    let owner = owner_of(&named.session);
    let mut failed = None;
    let written = shared.db.transact(|conn| {
        if rows::locked(conn, &named)?.last == 0 {
            match lines(conn, kept, &named) {
                Ok(()) => {}
                Err(error) => {
                    failed = Some(error.clone());
                    return Err(database::Error::decode(error));
                }
            }
            conn.execute(
                "UPDATE session_logs SET updated = ?2, owner = COALESCE(?3, owner) WHERE session = ?1",
                args![named.session, kept.touched(), owner],
            )?;
        }
        Ok(())
    });
    if let Err(error) = written {
        return Err(failed.unwrap_or_else(|| error.to_string()));
    }
    side_files(kept, &named, &cwd, store)?;
    shared.db.transact(|conn| mark(conn, name)).map_err(|error| error.to_string())
}

fn side_files(kept: &Kept, named: &Named, cwd: &Path, store: &DbSessions) -> Result<(), String> {
    let id = SessionId(named.session.clone());
    if let Some(checkpoints) = kept.side::<Vec<Checkpoint>>("checkpoints")
        && store.checkpoint_count(cwd, &id)? == 0
    {
        store.save_checkpoints(cwd, &id, &checkpoints)?;
    }
    if let Some(snapshot) = kept.side::<Snapshot>("snapshot")
        && store.load_snapshot(cwd, &id).is_none()
    {
        store.save_snapshot(cwd, &id, &snapshot)?;
    }
    if let Some(worktree) = kept.side::<WorktreeState>("worktree")
        && store.load_worktree(cwd, &id)?.is_none()
    {
        store.save_worktree(cwd, &id, &worktree)?;
    }
    Ok(())
}

fn lines(conn: &mut dyn Conn, kept: &Kept, named: &Named) -> Result<(), String> {
    let mut head = Head::default();
    let mut waiting: Vec<Line> = Vec::new();
    let logs = kept.logs();
    if let Some(saved) = kept.saved().filter(|_| !logs.iter().any(|log| !log.to_string_lossy().ends_with(".trace.jsonl"))) {
        let text = std::fs::read_to_string(&saved).map_err(|error| error.to_string())?;
        for message in serde_json::from_str::<Vec<Message>>(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, path = %saved.display(), "a saved conversation that does not parse was not imported");
            Vec::new()
        }) {
            waiting.push(Line::of(&Entry::Message(message))?);
        }
    }
    for path in logs {
        each_entry(&path, &mut |entry| {
            waiting.push(Line::brought(&entry)?);
            if waiting.len() >= WRITTEN_AT_ONCE {
                head = rows::append(conn, &named.session, head, &waiting).map_err(|error| error.to_string())?;
                waiting.clear();
            }
            Ok(())
        })?;
    }
    rows::append(conn, &named.session, head, &waiting).map_err(|error| error.to_string())?;
    Ok(())
}
