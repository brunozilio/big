use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use database::{Conn, args};
use domain::SecretId;
use domain::provider::RefreshHold;
use platform::sync::Locked;
use serde::{Deserialize, Serialize};

use super::seal::{Seal, Sealed};
use super::sealed::name;
use super::{Change, SecretStore, Secrets};
use crate::db::Db;
use crate::shared::cache::Cache;
use crate::shared::claims::Claims;
use crate::shared::{REFRESH, Shared, revision};

const REFRESH_WAIT: Duration = Duration::from_secs(60);
const TRIES: usize = 64;
const WRITTEN_AGAIN: usize = 4;
const WRITTEN_AFTER: Duration = Duration::from_millis(250);
const TEXT: &str = "text";
const CACHED: &str = "secret/";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Row {
    seal: String,
    #[serde(flatten)]
    sealed: Sealed,
    revision: String,
}

pub(crate) struct RowSecretStore {
    kept: Arc<Kept>,
}

struct Kept {
    db: Db,
    cache: Arc<Cache>,
    claims: Claims,
    current: Seal,
    previous: Option<Seal>,
    unreadable: Mutex<BTreeSet<String>>,
}

fn rows(conn: &mut dyn Conn, name: &str) -> database::Result<Vec<Row>> {
    let found =
        conn.query("SELECT seal, nonce, sealed, revision FROM sealed_secrets WHERE name = ?1 ORDER BY seal", args![name])?;
    found
        .iter()
        .map(|row| {
            Ok(Row {
                seal: row.get(0)?,
                sealed: Sealed { nonce: row.get(1)?, sealed: row.get(2)? },
                revision: row.get(3)?,
            })
        })
        .collect()
}

fn insert(conn: &mut dyn Conn, name: &str, row: &Row) -> database::Result<()> {
    conn.execute(
        "INSERT INTO sealed_secrets (name, seal, nonce, sealed, revision) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (name, seal) DO UPDATE SET nonce = excluded.nonce, sealed = excluded.sealed,
         revision = excluded.revision",
        args![name, row.seal, row.sealed.nonce, row.sealed.sealed, row.revision],
    )?;
    Ok(())
}

fn revision_of(rows: &[Row]) -> Option<&str> {
    rows.first().map(|row| row.revision.as_str())
}

impl Kept {
    fn seals(&self) -> impl Iterator<Item = &Seal> {
        std::iter::once(&self.current).chain(&self.previous)
    }

    fn sealed(&self, name: &str, secrets: &Secrets, revision: &str) -> Result<Vec<Row>, String> {
        self.seals()
            .map(|seal| {
                let sealed = seal.sealed(name, secrets)?;
                Ok(Row { seal: seal.named().to_owned(), sealed, revision: revision.to_owned() })
            })
            .collect()
    }

    fn opened(&self, name: &str, rows: &[Row]) -> Result<Option<Secrets>, String> {
        if rows.is_empty() {
            return Ok(None);
        }
        let opened = self.seals().find_map(|seal| {
            let row = rows.iter().find(|row| row.seal == seal.named())?;
            seal.opened(name, &row.sealed)
        });
        match opened {
            Some(secrets) => {
                self.unreadable.locked().remove(name);
                Ok(Some(secrets))
            }
            None => {
                self.unreadable.locked().insert(name.to_owned());
                tracing::error!(name, "a saved secret cannot be decrypted with the secrets key of this server");
                Err(format!("the secret {name} cannot be decrypted with the secrets key of this server; it was left as it is"))
            }
        }
    }

    fn read(&self, name: &str) -> Result<Vec<Row>, String> {
        self.db.read(|conn| rows(conn, name)).map_err(|error| format!("the saved secrets cannot be read: {error}"))
    }

    fn cached(&self, name: &str) -> Result<Vec<Row>, String> {
        let text = self.cache.read(&format!("{CACHED}{name}"), || {
            serde_json::to_string(&self.read(name)?).map_err(|error| error.to_string())
        })?;
        serde_json::from_str(&text).map_err(|error| error.to_string())
    }

    fn swapped(&self, name: &str, before: Option<&str>, after: &[Row]) -> Result<bool, String> {
        let swap = || {
            self.db.write(|conn| {
                let found = rows(conn, name)?;
                if revision_of(&found) != before {
                    return Ok(revision_of(&found).is_some() && revision_of(&found) == revision_of(after));
                }
                conn.execute("DELETE FROM sealed_secrets WHERE name = ?1", args![name])?;
                for row in after {
                    insert(conn, name, row)?;
                }
                Cache::told(conn, &format!("{CACHED}{name}"))?;
                Ok(true)
            })
        };
        let mut swapped = swap();
        for _ in 1..WRITTEN_AGAIN {
            if swapped.is_ok() {
                break;
            }
            platform::runtime::off_worker(|| std::thread::sleep(WRITTEN_AFTER));
            swapped = swap();
        }
        self.cache.forget(&format!("{CACHED}{name}"));
        swapped.map_err(|error| format!("the secrets could not be kept: {error}"))
    }

    fn resealed(&self, name: &str) -> Result<bool, String> {
        let Some(previous) = &self.previous else { return Ok(false) };
        let (current, stale) = (self.current.named().to_owned(), previous.named().to_owned());
        let moved = self.db.write(|conn| {
            let found = rows(conn, name)?;
            if found.iter().any(|row| row.seal == current) {
                return Ok(false);
            }
            let Some(row) = found.iter().find(|row| row.seal == stale) else { return Ok(false) };
            let Some(secrets) = previous.opened(name, &row.sealed) else { return Ok(false) };
            let sealed = self.current.sealed(name, &secrets).map_err(database::Error::decode)?;
            insert(conn, name, &Row { seal: current.clone(), sealed, revision: row.revision.clone() })?;
            Cache::told(conn, &format!("{CACHED}{name}"))?;
            Ok(true)
        });
        moved.map_err(|error| error.to_string())
    }

    fn reseal_everything(&self) -> Result<(), String> {
        let mut moved = 0;
        for name in self.names("SELECT DISTINCT name FROM sealed_secrets ORDER BY name")? {
            moved += usize::from(self.resealed(&name)?);
        }
        if moved > 0 {
            tracing::info!(moved, "saved secrets were sealed again with the new secrets key");
        }
        Ok(())
    }

    fn names(&self, sql: &str) -> Result<Vec<String>, String> {
        self.db.read(|conn| conn.all(sql, &[])).map_err(|error| format!("the saved secrets cannot be read: {error}"))
    }

    fn without_former_seals(&self) -> Result<(), String> {
        let current = self.current.named().to_owned();
        let cleared = self.db.write(|conn| {
            conn.execute(
                "DELETE FROM sealed_secrets WHERE seal <> ?1 AND EXISTS (
                     SELECT 1 FROM sealed_secrets kept
                     WHERE kept.name = sealed_secrets.name AND kept.seal = ?1 AND kept.revision = sealed_secrets.revision)",
                args![current],
            )
        });
        cleared.map(|_| ()).map_err(|error| error.to_string())
    }

    fn count_unreadable(&self) -> Result<(), String> {
        for name in self.names("SELECT DISTINCT name FROM sealed_secrets ORDER BY name")? {
            let _ = self.opened(&name, &self.read(&name)?);
        }
        Ok(())
    }
}

fn follow(kept: &Arc<Kept>) {
    if kept.previous.is_none() {
        return;
    }
    let follower: Weak<Kept> = Arc::downgrade(kept);
    kept.cache.follow(Arc::new(move |key| {
        let name = key.map(|key| key.strip_prefix(CACHED).map(str::to_owned));
        if name == Some(None) {
            return;
        }
        let follower = follower.clone();
        platform::named::spawn("reseal", move || {
            let Some(kept) = follower.upgrade() else { return };
            let resealed = match name.flatten() {
                Some(name) => kept.resealed(&name).map(drop),
                None => kept.reseal_everything(),
            };
            if let Err(error) = resealed {
                tracing::warn!(%error, "a secret another server saved was not sealed with the new secrets key");
            }
        });
    }));
}

impl RowSecretStore {
    pub(crate) fn open(shared: &Shared, key: [u8; 32], previous: Option<[u8; 32]>) -> Result<Self, String> {
        let previous = previous.filter(|previous| *previous != key).map(Seal::new);
        let kept = Arc::new(Kept {
            db: shared.db.clone(),
            cache: Arc::clone(&shared.cache),
            claims: shared.claims.clone(),
            current: Seal::new(key),
            previous,
            unreadable: Mutex::default(),
        });
        if kept.previous.is_some() {
            kept.reseal_everything()?;
        } else {
            kept.without_former_seals()?;
        }
        kept.count_unreadable()?;
        follow(&kept);
        Ok(Self { kept })
    }
}

impl SecretStore for RowSecretStore {
    fn add(&self, name: &str, secrets: &Secrets) -> Result<bool, String> {
        let rows = self.kept.sealed(name, secrets, &revision())?;
        self.kept.swapped(name, None, &rows)
    }

    fn get(&self, connection: SecretId) -> Result<Option<Secrets>, String> {
        let name = name(connection);
        self.kept.opened(&name, &self.kept.cached(&name)?)
    }

    fn change(&self, connection: SecretId, change: &mut Change<'_>) -> Result<(), String> {
        let name = name(connection);
        for _ in 0..TRIES {
            let found = self.kept.read(&name)?;
            let before = self.kept.opened(&name, &found)?;
            let mut after = before.clone();
            change(&mut after)?;
            if after == before {
                return Ok(());
            }
            let rows = match &after {
                Some(secrets) => self.kept.sealed(&name, secrets, &revision())?,
                None => Vec::new(),
            };
            if self.kept.swapped(&name, revision_of(&found), &rows)? {
                return Ok(());
            }
        }
        Err("the secret kept changing while it was being saved; try again".to_owned())
    }

    fn delete(&self, connection: SecretId) -> Result<(), String> {
        let name = name(connection);
        let gone = self.kept.db.write(|conn| {
            conn.execute("DELETE FROM sealed_secrets WHERE name = ?1", args![name])?;
            Cache::told(conn, &format!("{CACHED}{name}"))
        });
        self.kept.cache.forget(&format!("{CACHED}{name}"));
        self.kept.unreadable.locked().remove(&name);
        gone.map_err(|error| format!("the secrets could not be forgotten: {error}"))
    }

    fn unkept(&self) -> Option<String> {
        let unreadable = self.kept.unreadable.locked().len();
        (unreadable > 0).then(|| {
            format!(
                "{unreadable} saved secret(s) in the database cannot be decrypted with the secrets key of this server \
                 (was the key replaced?); they were left as they are. Give back the key that sealed them"
            )
        })
    }

    fn sealed(&self, name: &str, text: &str) -> Result<String, String> {
        let secrets = Secrets::from([(TEXT.to_owned(), text.to_owned())]);
        let rows = self.kept.sealed(name, &secrets, "")?;
        serde_json::to_string(&rows).map_err(|error| error.to_string())
    }

    fn unsealed(&self, name: &str, sealed: &str) -> Result<String, String> {
        let rows: Vec<Row> = serde_json::from_str(sealed).map_err(|error| error.to_string())?;
        let opened = self.kept.seals().find_map(|seal| {
            let row = rows.iter().find(|row| row.seal == seal.named())?;
            seal.opened(name, &row.sealed)
        });
        opened
            .and_then(|mut secrets| secrets.remove(TEXT))
            .ok_or_else(|| "this was sealed with another secrets key".to_owned())
    }

    fn hold_for_refresh(&self, connection: SecretId) -> Result<Option<RefreshHold>, String> {
        let held = self
            .kept
            .claims
            .within(&format!("{REFRESH}{connection}"), REFRESH_WAIT)
            .map_err(|error| format!("the sign-in refresh could not be locked: {error}"))?
            .ok_or_else(|| {
                format!("another server has been refreshing this sign-in for over {} s", REFRESH_WAIT.as_secs())
            })?;
        self.kept.cache.forget_all();
        Ok(Some(Box::new(held)))
    }

    fn apart(&self) -> bool {
        true
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
