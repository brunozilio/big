use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agent_engine::checkpoints::{Checkpoint, KEPT_AT_MOST, KEPT_BYTES_AT_MOST, digest_of, newest_kept, unpacked};
use agent_engine::sessions::{ANSWERING_ELSEWHERE, Places};
use database::{Conn, args};
use domain::LeftAlone;
use serde::{Deserialize, Serialize};

use super::rows::{self, Named};
use super::{DbSessions, failed};

const WORK: &str = "work";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Meta {
    prompt: String,
    history_len: usize,
    history_hash: String,
    files: BTreeMap<String, Option<String>>,
    #[serde(default)]
    joined_after: Option<usize>,
    #[serde(default)]
    files_dropped: bool,
    #[serde(default)]
    left: BTreeMap<String, Option<String>>,
    #[serde(default)]
    not_kept: BTreeMap<String, LeftAlone>,
}

struct Packed {
    meta: Meta,
    bytes: usize,
}

struct Packing<'a> {
    places: Places,
    sessions: &'a DbSessions,
    session: &'a str,
}

impl Packing<'_> {
    fn packed(&self, checkpoint: &Checkpoint) -> Result<Packed, String> {
        let mut files = BTreeMap::new();
        for (path, content) in &checkpoint.files {
            files.insert(self.places.key(path), content.as_deref().map(|text| self.kept(text)).transpose()?);
        }
        let meta = Meta {
            prompt: checkpoint.prompt.clone(),
            history_len: checkpoint.history_len,
            history_hash: checkpoint.history_hash.clone(),
            files,
            joined_after: checkpoint.joined_after,
            files_dropped: checkpoint.files_dropped,
            left: self.keyed(&checkpoint.left),
            not_kept: self.keyed(&checkpoint.not_kept),
        };
        Ok(Packed { meta, bytes: checkpoint.bytes() })
    }

    fn kept(&self, text: &str) -> Result<String, String> {
        let bytes = unpacked(text)?;
        let digest = digest_of(&bytes);
        if !self.sessions.contents.has(self.session, &digest)? {
            self.sessions.contents.keep(self.session, &digest, &bytes)?;
        }
        Ok(digest)
    }

    fn keyed<T: Clone>(&self, all: &BTreeMap<PathBuf, T>) -> BTreeMap<String, T> {
        all.iter().map(|(path, value)| (self.places.key(path), value.clone())).collect()
    }

    fn placed<T: Clone>(&self, all: &BTreeMap<String, T>) -> BTreeMap<PathBuf, T> {
        all.iter().map(|(key, value)| (self.places.folder(key), value.clone())).collect()
    }

    fn unpacked(&self, meta: Meta) -> Result<Checkpoint, String> {
        let mut files = BTreeMap::new();
        for (key, digest) in &meta.files {
            let content = match digest {
                Some(digest) => {
                    Some(agent_engine::checkpoints::packed(&self.sessions.contents.read(self.session, digest)?))
                }
                None => None,
            };
            files.insert(self.places.folder(key), content);
        }
        Ok(Checkpoint {
            prompt: meta.prompt,
            history_len: meta.history_len,
            history_hash: meta.history_hash,
            files,
            joined_after: meta.joined_after,
            files_dropped: meta.files_dropped,
            left: self.placed(&meta.left),
            not_kept: self.placed(&meta.not_kept),
        })
    }
}

fn same_turn(one: &Meta, other: &Meta) -> bool {
    one.prompt == other.prompt
        && one.history_len == other.history_len
        && one.history_hash == other.history_hash
        && one.joined_after == other.joined_after
}

fn read(text: &str) -> database::Result<Meta> {
    serde_json::from_str(text).map_err(|error| database::Error::decode(error.to_string()))
}

fn put(conn: &mut dyn Conn, session: &str, position: i64, packed: &Packed) -> database::Result<()> {
    let meta = serde_json::to_string(&packed.meta).map_err(|error| database::Error::decode(error.to_string()))?;
    conn.execute(
        "INSERT INTO session_checkpoints (session, position, meta, dropped, bytes) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (session, position) DO UPDATE SET meta = excluded.meta, dropped = excluded.dropped,
         bytes = excluded.bytes",
        args![session, position, meta, packed.meta.files_dropped, packed.bytes],
    )?;
    Ok(())
}

fn capped(conn: &mut dyn Conn, session: &str) -> database::Result<()> {
    let rows = conn.query(
        "SELECT position, bytes FROM session_checkpoints WHERE session = ?1 AND dropped = 0 ORDER BY position DESC",
        args![session],
    )?;
    let sizes: Vec<usize> = rows.iter().map(|row| row.get(1)).collect::<database::Result<_>>()?;
    for row in rows.iter().skip(newest_kept(&sizes, KEPT_AT_MOST, KEPT_BYTES_AT_MOST)) {
        let position: i64 = row.get(0)?;
        let sql = "SELECT meta FROM session_checkpoints WHERE session = ?1 AND position = ?2";
        let Some(text) = conn.one::<String>(sql, args![session, position])? else { continue };
        let meta = Meta {
            files: BTreeMap::new(),
            left: BTreeMap::new(),
            not_kept: BTreeMap::new(),
            files_dropped: true,
            ..read(&text)?
        };
        put(conn, session, position, &Packed { meta, bytes: 0 })?;
    }
    Ok(())
}

fn metas(conn: &mut dyn Conn, session: &str) -> database::Result<Vec<Meta>> {
    let texts: Vec<String> =
        conn.all("SELECT meta FROM session_checkpoints WHERE session = ?1 ORDER BY position", args![session])?;
    texts.iter().map(|text| read(text)).collect()
}

impl DbSessions {
    fn packing<'a>(&'a self, named: &'a Named, cwd: &Path) -> Packing<'a> {
        Packing { places: self.places.clone().first(WORK, cwd), sessions: self, session: &named.session }
    }

    pub(super) fn count_checkpoints(&self, named: &Named) -> Result<usize, String> {
        let sql = "SELECT COUNT(*) FROM session_checkpoints WHERE session = ?1";
        let count = self.db.read(|conn| conn.one::<i64>(sql, args![named.session])).map_err(failed)?;
        Ok(usize::try_from(count.unwrap_or(0)).unwrap_or(0))
    }

    pub(super) fn checkpoints(&self, named: &Named, cwd: &Path) -> Result<Vec<Checkpoint>, String> {
        let metas = self.db.read(|conn| metas(conn, &named.session)).map_err(failed)?;
        let packing = self.packing(named, cwd);
        metas.into_iter().map(|meta| packing.unpacked(meta)).collect()
    }

    pub(super) fn put_checkpoint(&self, named: &Named, cwd: &Path, checkpoint: &Checkpoint) -> Result<(), String> {
        let packed = self.packing(named, cwd).packed(checkpoint)?;
        self.changed_checkpoints(named, |conn| {
            let last = conn.row(
                "SELECT position, meta FROM session_checkpoints WHERE session = ?1 ORDER BY position DESC LIMIT 1",
                args![named.session],
            )?;
            let position = match last {
                Some(row) if same_turn(&read(&row.get::<String>(1)?)?, &packed.meta) => row.get(0)?,
                Some(row) => row.get::<i64>(0)? + 1,
                None => 0,
            };
            put(conn, &named.session, position, &packed)?;
            capped(conn, &named.session)
        })
    }

    pub(super) fn replace_checkpoints(&self, named: &Named, cwd: &Path, all: &[Checkpoint]) -> Result<(), String> {
        let packing = self.packing(named, cwd);
        let packed: Vec<Packed> = all.iter().map(|one| packing.packed(one)).collect::<Result<_, _>>()?;
        self.changed_checkpoints(named, |conn| {
            conn.execute("DELETE FROM session_checkpoints WHERE session = ?1", args![named.session])?;
            for (position, one) in packed.iter().enumerate() {
                put(conn, &named.session, i64::try_from(position).unwrap_or(i64::MAX), one)?;
            }
            Ok(())
        })
    }

    fn changed_checkpoints(
        &self,
        named: &Named,
        change: impl FnOnce(&mut dyn Conn) -> database::Result<()> + Send,
    ) -> Result<(), String> {
        let changed = self.db.transact(|conn| {
            rows::locked(conn, named)?;
            if !self.fenced(conn, &named.session)? {
                return Ok(None);
            }
            change(conn)?;
            let kept = metas(conn, &named.session)?;
            let digests: BTreeSet<String> = kept.into_iter().flat_map(|meta| meta.files.into_values().flatten()).collect();
            Ok(Some(digests.into_iter().collect::<Vec<String>>()))
        });
        let digests = changed.map_err(failed)?.ok_or_else(|| ANSWERING_ELSEWHERE.to_owned())?;
        self.contents.keep_only(&named.session, &digests)
    }
}
