use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use platform::file_lock::{Exclusive, Kept};
use platform::store::{Document, Error};
use platform::sync::Locked;

const REFRESH_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

use domain::SecretId;
use domain::legacy::OWNER_DIR;

use super::seal::{Seal, Sealed};
use super::{Change, SecretStore, Secrets};

type Entries = BTreeMap<String, Sealed>;

pub struct SealedSecretStore {
    vault: Document,
    cipher: Seal,
    previous: Option<Seal>,
    unreadable: Mutex<Option<String>>,
}

impl std::fmt::Debug for SealedSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedSecretStore").field("path", &self.vault.path()).finish_non_exhaustive()
    }
}

impl SealedSecretStore {
    #[cfg(test)]
    pub fn open(path: &Path, key: [u8; 32]) -> Result<Self, String> {
        Self::rotating(path, key, None)
    }

    pub fn rotating(path: &Path, key: [u8; 32], previous: Option<[u8; 32]>) -> Result<Self, String> {
        let vault = Document::at(path);
        let entries = match vault.read::<Entries>() {
            Ok(entries) => entries.unwrap_or_default(),
            Err(error @ Error::Corrupt { .. }) => {
                tracing::warn!(%error, "the secrets file did not parse; kept aside");
                Entries::new()
            }
            Err(error) => return Err(format!("the secrets file cannot be used: {error}")),
        };
        let previous = previous.filter(|previous| *previous != key).map(Seal::new);
        let store = Self { vault, cipher: Seal::new(key), previous, unreadable: Mutex::new(None) };
        let entries = if store.previous.is_some() { store.resealed(entries)? } else { entries };
        let closed = entries.iter().filter(|(name, entry)| store.opened(name, entry).is_none()).count();
        if closed > 0 {
            store.found_unreadable(closed);
        }
        Ok(store)
    }

    fn resealed(&self, entries: Entries) -> Result<Entries, String> {
        let stale = |entries: &Entries| entries.iter().any(|(name, entry)| self.cipher.opened(name, entry).is_none());
        if !stale(&entries) {
            return Ok(entries);
        }
        let mut moved = 0;
        let kept = self.vault.try_update(|entries: &mut Entries| {
            for (name, entry) in entries.iter_mut() {
                if self.cipher.opened(name, entry).is_some() {
                    continue;
                }
                let Some(secrets) = self.previous.as_ref().and_then(|previous| previous.opened(name, entry)) else {
                    continue;
                };
                *entry = self.sealed(name, &secrets)?;
                moved += 1;
            }
            Ok::<Entries, String>(entries.clone())
        });
        let entries = kept.map_err(|error| error.to_string())??;
        if moved > 0 {
            tracing::info!(moved, "saved secrets were sealed again with the new secrets key");
        }
        Ok(entries)
    }

    fn found_unreadable(&self, count: usize) -> String {
        let reason = format!(
            "{count} saved secret{} in {} cannot be decrypted with this machine's key (was the key replaced?); they \
             were left as they are. Restore the key that sealed them, or move that file aside to start over",
            if count == 1 { "" } else { "s" },
            self.vault.path().display()
        );
        tracing::error!(%reason, "the secrets vault holds entries this key cannot open");
        self.unreadable.locked().replace(reason.clone());
        reason
    }

    fn opened_or_refused(&self, name: &str, entry: Option<&Sealed>) -> Result<Option<Secrets>, String> {
        let Some(entry) = entry else { return Ok(None) };
        self.opened(name, entry).map(Some).ok_or_else(|| self.found_unreadable(1))
    }

    fn sealed(&self, name: &str, secrets: &Secrets) -> Result<Sealed, String> {
        self.cipher.sealed(name, secrets)
    }

    fn opened(&self, name: &str, entry: &Sealed) -> Option<Secrets> {
        self.cipher.opened(name, entry).or_else(|| self.previous.as_ref().and_then(|previous| previous.opened(name, entry)))
    }

    #[cfg(test)]
    fn key_at(path: &Path) -> Result<[u8; 32], String> {
        super::key::at(path, super::key::Keeper::File)
    }
}

pub(super) fn entries_of(path: &Path, keys: &[[u8; 32]]) -> Result<Vec<(String, Secrets)>, String> {
    let entries = Document::at(path).read::<Entries>().map_err(|error| format!("the secrets file cannot be used: {error}"))?;
    let seals: Vec<Seal> = keys.iter().map(|key| Seal::new(*key)).collect();
    let mut closed = 0;
    let mut opened = Vec::new();
    for (name, entry) in entries.unwrap_or_default() {
        match seals.iter().find_map(|seal| seal.opened(&name, &entry)) {
            Some(secrets) => opened.push((name, secrets)),
            None => closed += 1,
        }
    }
    if closed > 0 {
        return Err(format!("{closed} saved secret(s) in {} cannot be opened with the keys given", path.display()));
    }
    Ok(opened)
}

pub(super) fn name(connection: SecretId) -> String {
    format!("{OWNER_DIR}/{connection}")
}

impl SecretStore for SealedSecretStore {
    fn get(&self, connection: SecretId) -> Result<Option<Secrets>, String> {
        let name = name(connection);
        let entry = match self.vault.read::<Entries>() {
            Ok(entries) => entries.unwrap_or_default().remove(&name),
            Err(Error::Corrupt { .. }) => None,
            Err(error) => return Err(format!("the secrets file cannot be used: {error}")),
        };
        self.opened_or_refused(&name, entry.as_ref())
    }

    fn change(&self, connection: SecretId, change: &mut Change<'_>) -> Result<(), String> {
        let name = name(connection);
        let kept = self.vault.try_update(|entries: &mut Entries| {
            let mut secrets = self.opened_or_refused(&name, entries.get(&name))?;
            change(&mut secrets)?;
            match secrets {
                Some(secrets) => entries.insert(name.clone(), self.sealed(&name, &secrets)?),
                None => entries.remove(&name),
            };
            Ok::<(), String>(())
        });
        kept.map_err(|error| error.to_string())?
    }

    fn unkept(&self) -> Option<String> {
        self.unreadable.locked().clone()
    }

    fn hold_for_refresh(&self, connection: SecretId) -> Result<Option<domain::provider::RefreshHold>, String> {
        let beside = self.vault.path().with_file_name(format!("refresh-{connection}"));
        let held = Exclusive::within(&beside, REFRESH_WAIT, Kept::OnlyWhileHeld)
            .map_err(|error| format!("the sign-in refresh could not be locked: {error}"))?
            .ok_or_else(|| {
                format!("another process has been refreshing this sign-in for over {} s", REFRESH_WAIT.as_secs())
            })?;
        Ok(Some(Box::new(held)))
    }

    fn delete(&self, connection: SecretId) -> Result<(), String> {
        let forgotten = self.vault.update(|entries: &mut Entries| entries.remove(&name(connection)));
        forgotten.map(|_| ()).map_err(|error| format!("the secrets could not be forgotten: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_processes_on_one_file_keep_each_others_secrets() {
        let dir = tempfile::tempdir().expect("dir");
        let key = SealedSecretStore::key_at(&dir.path().join("secrets.key")).expect("key");
        let file = dir.path().join("secrets.json");
        let (one, two) =
            (SealedSecretStore::open(&file, key).expect("one"), SealedSecretStore::open(&file, key).expect("two"));
        let (a, b) = (SecretId::new(), SecretId::new());
        one.set(a, &Secrets::from([("k".into(), "from one".into())])).expect("set a");
        two.set(b, &Secrets::from([("k".into(), "from two".into())])).expect("set b");
        assert_eq!(two.get(a).expect("read").and_then(|s| s.get("k").cloned()).as_deref(), Some("from one"));
        assert_eq!(one.get(b).expect("read").and_then(|s| s.get("k").cloned()).as_deref(), Some("from two"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).expect("meta").permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn writers_at_once_lose_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let key = SealedSecretStore::key_at(&dir.path().join("secrets.key")).expect("key");
        let file = dir.path().join("secrets.json");
        let ids: Vec<SecretId> = (0..8).map(|_| SecretId::new()).collect();
        std::thread::scope(|scope| {
            for id in &ids {
                let store = SealedSecretStore::open(&file, key).expect("store");
                scope.spawn(move || store.set(*id, &secrets()).expect("set"));
            }
        });
        let reader = SealedSecretStore::open(&file, key).expect("reader");
        assert!(ids.iter().all(|id| reader.get(*id).expect("read").is_some()));
    }

    fn secrets() -> Secrets {
        Secrets::from([("api_key".to_owned(), "lin_api_very_secret".to_owned())])
    }

    #[test]
    fn secrets_survive_reopening_and_never_sit_in_the_clear() {
        let dir = tempfile::tempdir().expect("dir");
        let (path, key) =
            (dir.path().join("secrets.json"), SealedSecretStore::key_at(&dir.path().join("secrets.key")).expect("key"));
        let connection = SecretId::new();
        SealedSecretStore::open(&path, key).expect("open").set(connection, &secrets()).expect("set");
        let reopened = SealedSecretStore::open(&path, key).expect("reopen");
        assert_eq!(reopened.get(connection), Ok(Some(secrets())));
        assert!(!std::fs::read_to_string(&path).expect("read").contains("very_secret"));
    }

    #[test]
    fn a_new_key_with_the_previous_one_seals_every_saved_secret_again() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("secrets.json");
        let (old, new) = ([1; 32], [2; 32]);
        let (kept, stranger) = (SecretId::new(), SecretId::new());
        SealedSecretStore::open(&path, old).expect("old").set(kept, &secrets()).expect("set");
        SealedSecretStore::open(&path, [3; 32]).expect("other").set(stranger, &secrets()).expect("set");
        let before = std::fs::read_to_string(&path).expect("read");
        let rotated = SealedSecretStore::rotating(&path, new, Some(old)).expect("rotated");
        assert_eq!(rotated.get(kept), Ok(Some(secrets())));
        assert!(rotated.unkept().is_some_and(|reason| reason.starts_with("1 saved secret ")), "only the stranger stays shut");
        assert_ne!(std::fs::read_to_string(&path).expect("read"), before);
        let alone = SealedSecretStore::open(&path, new).expect("new alone");
        assert_eq!(alone.get(kept), Ok(Some(secrets())), "the new key opens it without the previous one");
        assert!(SealedSecretStore::open(&path, old).expect("old alone").get(kept).is_err());
    }

    #[test]
    fn another_key_opens_nothing_and_the_key_is_kept() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("secrets.json");
        let key_path = dir.path().join("secrets.key");
        let key = SealedSecretStore::key_at(&key_path).expect("key");
        assert_eq!(SealedSecretStore::key_at(&key_path).expect("again"), key, "made once, then read");
        let connection = SecretId::new();
        SealedSecretStore::open(&path, key).expect("open").set(connection, &secrets()).expect("set");
        let stranger = SealedSecretStore::open(&path, [9; 32]).expect("open");
        assert!(stranger.get(connection).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for file in [&path, &key_path] {
                assert_eq!(std::fs::metadata(file).expect("meta").permissions().mode() & 0o777, 0o600);
            }
        }
    }

    #[test]
    fn an_entry_moved_to_another_connection_does_not_open() {
        let dir = tempfile::tempdir().expect("dir");
        let store = SealedSecretStore::open(&dir.path().join("secrets.json"), [3; 32]).expect("open");
        let (a, b) = (SecretId::new(), SecretId::new());
        store.set(a, &secrets()).expect("set");
        let moved = store.vault.update(|entries: &mut Entries| {
            let sealed = entries.get(&name(a)).cloned();
            entries.extend(sealed.clone().map(|sealed| (name(b), sealed)));
            sealed.is_some()
        });
        assert!(moved.expect("moved"), "the sealed entry now also sits under the other connection");
        assert_eq!(store.get(a), Ok(Some(secrets())));
        assert!(store.get(b).is_err());
    }

    #[test]
    fn a_secrets_file_that_does_not_parse_is_kept_aside_and_a_fresh_one_opens() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("secrets.json");
        std::fs::write(&path, "{ not json").expect("write");

        let store = SealedSecretStore::open(&path, [3; 32]).expect("a fresh store opens");

        let connection = SecretId::new();
        store.set(connection, &secrets()).expect("set");
        assert_eq!(store.get(connection), Ok(Some(secrets())));
        let aside: Vec<String> = std::fs::read_dir(dir.path())
            .expect("list")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("secrets.json.corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!(std::fs::read_to_string(dir.path().join(&aside[0])).expect("aside"), "{ not json");
    }

    #[test]
    fn entries_this_key_cannot_open_are_said_and_never_overwritten() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("secrets.json");
        let connection = SecretId::new();
        SealedSecretStore::open(&path, [3; 32]).expect("open").set(connection, &secrets()).expect("set");
        let before = std::fs::read(&path).expect("read");

        let stranger = SealedSecretStore::open(&path, [9; 32]).expect("open");

        let said = stranger.unkept().expect("the unreadable entry is said");
        assert!(said.contains("cannot be decrypted") && said.contains(&path.display().to_string()), "{said}");
        assert!(stranger.get(connection).is_err());
        let updated = stranger.update(connection, &mut |secrets| {
            secrets.insert("other".into(), "x".into());
        });
        assert!(updated.expect_err("refused").contains("cannot be decrypted"));
        let replaced = stranger.set(connection, &secrets());
        assert!(replaced.expect_err("refused").contains("cannot be decrypted"));
        assert_eq!(std::fs::read(&path).expect("read"), before, "the sealed entries are as they were");
        assert_eq!(SealedSecretStore::open(&path, [3; 32]).expect("open").get(connection), Ok(Some(secrets())));
    }

    #[test]
    fn an_entry_that_stops_opening_after_the_store_opened_is_said_on_the_next_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("secrets.json");
        let store = SealedSecretStore::open(&path, [3; 32]).expect("open");
        assert_eq!(store.unkept(), None);
        let connection = SecretId::new();
        SealedSecretStore::open(&path, [9; 32]).expect("open").set(connection, &secrets()).expect("set");

        assert!(store.get(connection).is_err());

        assert!(store.unkept().expect("said").contains("cannot be decrypted"));
    }

    #[test]
    fn forgetting_removes_the_entry() {
        let dir = tempfile::tempdir().expect("dir");
        let store = SealedSecretStore::open(&dir.path().join("secrets.json"), [3; 32]).expect("open");
        let connection = SecretId::new();
        store.set(connection, &secrets()).expect("set");
        store.delete(connection).expect("deleted");
        assert_eq!(store.get(connection), Ok(None));
    }
}
