mod checkpoints;
pub(crate) mod contents;
pub(crate) mod rows;
mod store;
mod stored;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_engine::sessions::{ANSWERING_ELSEWHERE, Entry, Places};
use database::{Claim, Conn};
use domain::SessionId;
use platform::sync::Locked;

use self::contents::{Contents, RowContents};
use self::stored::StoredContents;
use self::rows::{Head, Line, Named};
use super::claims::{Claims, Held};
use super::documents::Documents;
use super::{SESSION, Shared};
use crate::db::Db;

const TRACE_BUFFERED_AT_MOST: usize = 256 * 1024;
const TRACE_WAITS_AT_MOST: Duration = Duration::from_secs(1);
const TRACE_KEPT_AT_MOST: usize = 16 * 1024 * 1024;
const REMEMBERED_AT_MOST: usize = 4_096;
const SEEN_AT_MOST: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Persisted {
    messages: usize,
    digest: u64,
    talk: i64,
}

struct Waiting {
    lines: Vec<Line>,
    bytes: usize,
    since: Instant,
}

#[derive(Default)]
struct Seen {
    last: i64,
    bytes: usize,
    entries: Vec<Entry>,
}

#[derive(Default)]
struct Counted {
    appends: AtomicU64,
    bytes: AtomicU64,
    rereads: AtomicU64,
}

pub(crate) struct DbSessions {
    db: Db,
    claims: Claims,
    places: Places,
    documents: Documents,
    contents: Arc<dyn Contents>,
    persisted: Mutex<HashMap<String, Persisted>>,
    traced: Mutex<HashMap<String, Waiting>>,
    seen: Mutex<HashMap<String, Seen>>,
    named: Mutex<HashMap<(String, String), String>>,
    holding: Arc<Mutex<HashMap<String, Claim>>>,
    counted: Counted,
    notices: Mutex<Vec<String>>,
}

struct Answering {
    _held: Held,
    session: String,
    holding: Arc<Mutex<HashMap<String, Claim>>>,
}

impl Drop for Answering {
    fn drop(&mut self) {
        self.holding.locked().remove(&self.session);
    }
}

pub(super) fn failed(error: impl std::fmt::Display) -> String {
    format!("the saved conversation could not be used: {error}")
}

impl DbSessions {
    pub(crate) fn on(shared: &Shared) -> Self {
        let contents = Arc::new(StoredContents::over(RowContents::new(shared.db.clone())));
        Self {
            db: shared.db.clone(),
            claims: shared.claims.clone(),
            places: shared.places.clone(),
            documents: shared.documents(),
            contents,
            persisted: Mutex::default(),
            traced: Mutex::default(),
            seen: Mutex::default(),
            named: Mutex::default(),
            holding: Arc::default(),
            counted: Counted::default(),
            notices: Mutex::default(),
        }
    }

    fn named(&self, cwd: &Path, id: &SessionId) -> Result<Named, String> {
        let mut named = Named::new(&self.places, cwd, id);
        let key = (named.place.clone(), id.0.clone());
        if let Some(known) = self.named.locked().get(&key) {
            named.session.clone_from(known);
            return Ok(named);
        }
        if let Some(found) = self.db.read(|conn| rows::found(conn, cwd, id)).map_err(failed)? {
            self.remember(key, &found);
            named.session = found;
        }
        Ok(named)
    }

    fn remember(&self, key: (String, String), session: &str) {
        let mut named = self.named.locked();
        if named.len() >= REMEMBERED_AT_MOST {
            named.clear();
        }
        named.insert(key, session.to_owned());
    }

    fn fenced(&self, conn: &mut dyn Conn, session: &str) -> database::Result<bool> {
        let ours = self.holding.locked().get(session).cloned();
        match ours {
            Some(claim) => claim.stands(conn),
            None => Ok(Claim::holder_of(conn, &claim_of(session))?.is_none()),
        }
    }

    fn appended(
        &self,
        named: &Named,
        write: impl FnOnce(&mut dyn Conn, Head) -> database::Result<Vec<Line>> + Send,
    ) -> Result<Option<Head>, String> {
        let waiting = self.traced.locked().remove(&named.session);
        let traced = waiting.as_ref().map(|waiting| waiting.lines.as_slice()).unwrap_or_default();
        let appended = self.db.transact(|conn| {
            let before = rows::locked(conn, named)?;
            if !self.fenced(conn, &named.session)? {
                return Ok(None);
            }
            let mut lines = traced.to_vec();
            lines.extend(write(conn, before)?);
            let after = if lines.is_empty() { before } else { rows::append(conn, &named.session, before, &lines)? };
            Ok(Some((after, lines.iter().map(Line::bytes).sum::<usize>())))
        });
        match appended {
            Ok(Some((head, bytes))) => {
                if bytes > 0 {
                    self.counted.appends.fetch_add(1, Ordering::Relaxed);
                    self.counted.bytes.fetch_add(u64::try_from(bytes).unwrap_or(0), Ordering::Relaxed);
                }
                Ok(Some(head))
            }
            Ok(None) => {
                self.persisted.locked().remove(&named.session);
                Err(ANSWERING_ELSEWHERE.to_owned())
            }
            Err(error) => {
                self.put_back(&named.session, waiting);
                Err(failed(error))
            }
        }
    }

    fn put_back(&self, session: &str, waiting: Option<Waiting>) {
        let Some(mut waiting) = waiting.filter(|waiting| waiting.bytes <= TRACE_KEPT_AT_MOST) else { return };
        let mut traced = self.traced.locked();
        if let Some(newer) = traced.remove(session) {
            waiting.bytes += newer.bytes;
            waiting.lines.extend(newer.lines);
        }
        traced.insert(session.to_owned(), waiting);
    }

    fn trace(&self, named: &Named, entry: &Entry) -> Result<(), String> {
        let line = Line::of(entry)?;
        let due = {
            let mut traced = self.traced.locked();
            let waiting = traced.entry(named.session.clone()).or_insert_with(|| Waiting {
                lines: Vec::new(),
                bytes: 0,
                since: Instant::now(),
            });
            waiting.bytes += line.bytes();
            waiting.lines.push(line);
            waiting.bytes >= TRACE_BUFFERED_AT_MOST || waiting.since.elapsed() >= TRACE_WAITS_AT_MOST
        };
        if due { self.write_traced(named) } else { Ok(()) }
    }

    fn write_traced(&self, named: &Named) -> Result<(), String> {
        if self.traced.locked().get(&named.session).is_none_or(|waiting| waiting.lines.is_empty()) {
            return Ok(());
        }
        self.appended(named, |_, _| Ok(Vec::new())).map(|_| ())
    }

    fn flushed(&self, cwd: &Path, id: &SessionId) {
        let written = self.named(cwd, id).and_then(|named| self.write_traced(&named));
        if let Err(error) = written {
            tracing::warn!(%error, "the trace of this run could not be written");
        }
    }

    fn held(&self, named: &Named) -> Result<agent_engine::sessions::Hold, String> {
        let held = self.claims.left(&claim_of(&named.session)).map_err(failed)?;
        let held = held.ok_or_else(|| ANSWERING_ELSEWHERE.to_owned())?;
        self.holding.locked().insert(named.session.clone(), held.claim.clone());
        self.persisted.locked().remove(&named.session);
        let loss = held.loss.clone();
        let answering =
            Answering { _held: held, session: named.session.clone(), holding: Arc::clone(&self.holding) };
        Ok(agent_engine::sessions::Hold::until_lost(answering, loss))
    }
}

fn claim_of(session: &str) -> String {
    format!("{SESSION}{session}")
}
