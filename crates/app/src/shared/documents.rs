use std::sync::Arc;

use database::{Conn, args};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::cache::Cache;
use super::revision;
use crate::db::Db;

const TRIES: usize = 64;

#[derive(Clone)]
pub(crate) struct Documents {
    db: Db,
    cache: Arc<Cache>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Kept {
    body: String,
    revision: String,
}

fn key(kind: &str, id: &str) -> String {
    format!("document/{kind}/{id}")
}

fn row(conn: &mut dyn Conn, kind: &str, id: &str) -> database::Result<Option<Kept>> {
    let found = conn.row("SELECT body, revision FROM kept_documents WHERE kind = ?1 AND id = ?2", args![kind, id])?;
    found.map(|row| Ok(Kept { body: row.get(0)?, revision: row.get(1)? })).transpose()
}

pub(crate) fn put(conn: &mut dyn Conn, kind: &str, id: &str, body: &str) -> database::Result<()> {
    conn.execute(
        "INSERT INTO kept_documents (kind, id, body, revision) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (kind, id) DO UPDATE SET body = excluded.body, revision = excluded.revision",
        args![kind, id, body, revision()],
    )?;
    Cache::told(conn, &key(kind, id))
}

pub(crate) fn put_first(conn: &mut dyn Conn, kind: &str, id: &str, body: &str) -> database::Result<bool> {
    let added = conn.execute(
        "INSERT INTO kept_documents (kind, id, body, revision) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (kind, id) DO NOTHING",
        args![kind, id, body, revision()],
    )?;
    Cache::told(conn, &key(kind, id))?;
    Ok(added > 0)
}

impl Documents {
    pub(crate) fn new(db: Db, cache: Arc<Cache>) -> Self {
        Self { db, cache }
    }

    pub(crate) fn read<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>, String> {
        let text = self.cache.read(&key(kind, id), || {
            let found = self.db.read(|conn| row(conn, kind, id)).map_err(|error| error.to_string())?;
            Ok::<String, String>(found.map(|kept| kept.body).unwrap_or_default())
        })?;
        if text.is_empty() { Ok(None) } else { parsed(kind, &text).map(Some) }
    }

    pub(crate) fn fresh<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>, String> {
        let found = self.db.read(|conn| row(conn, kind, id)).map_err(|error| error.to_string())?;
        found.map(|kept| parsed(kind, &kept.body)).transpose()
    }

    pub(crate) fn write(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<(), String> {
        let body = serde_json::to_string(value).map_err(|error| error.to_string())?;
        let kept = self.db.transact(|conn| put(conn, kind, id, &body)).map_err(|error| error.to_string());
        self.cache.forget(&key(kind, id));
        kept
    }

    pub(crate) fn ids(&self, kind: &str, prefix: &str) -> Result<Vec<String>, String> {
        let found = self.db.read(|conn| {
            conn.all::<String>(
                "SELECT id FROM kept_documents WHERE kind = ?1 AND substr(id, 1, length(?2)) = ?2 ORDER BY id",
                args![kind, prefix],
            )
        });
        found.map_err(|error| error.to_string())
    }

    pub(crate) fn remove(&self, kind: &str, id: &str) -> Result<(), String> {
        let gone = self.db.transact(|conn| {
            conn.execute("DELETE FROM kept_documents WHERE kind = ?1 AND id = ?2", args![kind, id])?;
            Cache::told(conn, &key(kind, id))
        });
        self.cache.forget(&key(kind, id));
        gone.map_err(|error| error.to_string())
    }

    pub(crate) fn update<T, R>(
        &self,
        kind: &str,
        id: &str,
        change: &mut dyn FnMut(&mut T) -> Result<R, String>,
    ) -> Result<R, String>
    where
        T: DeserializeOwned + Serialize + Default,
    {
        for _ in 0..TRIES {
            let found = self.db.read(|conn| row(conn, kind, id)).map_err(|error| error.to_string())?;
            let mut value: T = match &found {
                Some(kept) => parsed(kind, &kept.body)?,
                None => T::default(),
            };
            let outcome = change(&mut value)?;
            let body = serde_json::to_string(&value).map_err(|error| error.to_string())?;
            if found.as_ref().is_some_and(|kept| kept.body == body) {
                return Ok(outcome);
            }
            if self.swapped(kind, id, found.as_ref(), &body)? {
                return Ok(outcome);
            }
        }
        Err(format!("the {kind} kept changing while they were being saved; try again"))
    }

    fn swapped(&self, kind: &str, id: &str, found: Option<&Kept>, body: &str) -> Result<bool, String> {
        let next = revision();
        let before = found.map(|kept| kept.revision.clone());
        let swapped = self.db.transact(|conn| {
            let changed = match &before {
                Some(before) => conn.execute(
                    "UPDATE kept_documents SET body = ?3, revision = ?4 WHERE kind = ?1 AND id = ?2 AND revision = ?5",
                    args![kind, id, body, next, before],
                )?,
                None => conn.execute(
                    "INSERT INTO kept_documents (kind, id, body, revision) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (kind, id) DO NOTHING",
                    args![kind, id, body, next],
                )?,
            };
            if changed > 0 {
                Cache::told(conn, &key(kind, id))?;
            }
            Ok(changed > 0)
        });
        self.cache.forget(&key(kind, id));
        swapped.map_err(|error| error.to_string())
    }
}

fn parsed<T: DeserializeOwned>(kind: &str, text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|error| format!("the saved {kind} cannot be read: {error}"))
}
