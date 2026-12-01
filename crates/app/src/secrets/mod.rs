mod key;
mod rows;
mod seal;
mod sealed;
mod unkept;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use platform::sync::Locked;

use domain::SecretId;

use self::key::Keeper;

pub(crate) use self::rows::RowSecretStore;
pub use self::sealed::SealedSecretStore;
pub use self::unkept::{Unkept, refusal};

#[cfg(test)]
pub(crate) type Key = [u8; 32];
pub type Secrets = BTreeMap<String, String>;

pub type Change<'a> = dyn FnMut(&mut Option<Secrets>) -> Result<(), String> + 'a;

pub fn secret_named(kind: &str, name: &str) -> SecretId {
    let digest = agent_engine::checkpoints::digest_of(format!("{kind}/{name}").as_bytes());
    SecretId::from_uuid(uuid::Uuid::from_u128(u128::from_str_radix(&digest[..32], 16).unwrap_or(u128::MAX)))
}

pub trait SecretStore: Send + Sync {
    fn add(&self, _name: &str, _secrets: &Secrets) -> Result<bool, String> {
        Err("this vault takes no secrets from another".to_owned())
    }
    fn get(&self, connection: SecretId) -> Result<Option<Secrets>, String>;
    fn delete(&self, connection: SecretId) -> Result<(), String>;
    fn change(&self, connection: SecretId, change: &mut Change<'_>) -> Result<(), String>;

    fn set(&self, connection: SecretId, secrets: &Secrets) -> Result<(), String> {
        self.change(connection, &mut |kept| {
            *kept = Some(secrets.clone());
            Ok(())
        })
    }

    fn update(&self, connection: SecretId, change: &mut dyn FnMut(&mut Secrets)) -> Result<(), String> {
        self.change(connection, &mut |kept| {
            change(kept.get_or_insert_default());
            Ok(())
        })
    }

    fn apart(&self) -> bool {
        false
    }

    fn unkept(&self) -> Option<String> {
        None
    }

    fn sealed(&self, _name: &str, _text: &str) -> Result<String, String> {
        Err("this vault seals nothing for the other servers".to_owned())
    }

    fn unsealed(&self, _name: &str, _sealed: &str) -> Result<String, String> {
        Err("this vault opens nothing the other servers sealed".to_owned())
    }

    fn hold_for_refresh(&self, _connection: SecretId) -> Result<Option<domain::provider::RefreshHold>, String> {
        Ok(None)
    }
}

pub(crate) fn system_secrets(shared: Option<&crate::shared::Shared>) -> Arc<dyn SecretStore> {
    match shared {
        Some(shared) => secrets_on(shared),
        None => on_this_machine(),
    }
}

fn on_this_machine() -> Arc<dyn SecretStore> {
    static STORE: std::sync::OnceLock<Arc<dyn SecretStore>> = std::sync::OnceLock::new();
    Arc::clone(STORE.get_or_init(|| {
        let keychain = platform::keychain::SystemKeychain::new(brand::NAME);
        let keeper = system_keeper(Some(brand::secrets::BACKEND.get()), &keychain);
        let dir = crate::DataRoot::system().secrets();
        match brand::secrets::KEY_FILE.trim() {
            "" => kept_in(dir.as_deref(), keeper),
            file => given_key(dir.as_deref(), Path::new(file)),
        }
    }))
}

pub(crate) fn rows_with(shared: &crate::shared::Shared, key: [u8; 32]) -> Result<Arc<dyn SecretStore>, String> {
    Ok(Arc::new(RowSecretStore::open(shared, key, None)?))
}

fn system_keeper<'a>(choice: Option<&str>, keychain: &'a dyn platform::keychain::Keychain) -> Keeper<'a> {
    if cfg!(test) { Keeper::File } else { Keeper::chosen(choice, keychain) }
}

pub fn secrets_in(dir: Option<&Path>) -> Arc<dyn SecretStore> {
    kept_in(dir, Keeper::File)
}

fn kept_in(dir: Option<&Path>, keeper: Keeper<'_>) -> Arc<dyn SecretStore> {
    match sealed_in(dir, keeper) {
        Ok(store) => Arc::new(store),
        Err(reason) => {
            tracing::error!(%reason, "the sealed secrets file is unusable; no key can be kept");
            Arc::new(Unkept::because(reason))
        }
    }
}

fn given_key(dir: Option<&Path>, file: &Path) -> Arc<dyn SecretStore> {
    let opened = dir.ok_or_else(|| "this user has no data folder".to_owned()).and_then(|dir| {
        std::fs::create_dir_all(dir).map_err(|error| format!("{} cannot be made: {error}", dir.display()))?;
        SealedSecretStore::rotating(&dir.join("secrets.json"), key::given(file)?, previous_key())
    });
    match opened {
        Ok(store) => Arc::new(store),
        Err(reason) => {
            tracing::error!(%reason, "the secrets key file is unusable; no key can be kept");
            Arc::new(Unkept::because(reason))
        }
    }
}

fn sealed_in(dir: Option<&Path>, keeper: Keeper<'_>) -> Result<SealedSecretStore, String> {
    let dir = dir.ok_or("this user has no data folder")?;
    std::fs::create_dir_all(dir).map_err(|error| format!("{} cannot be made: {error}", dir.display()))?;
    let key = key::at(&dir.join("secrets.key"), keeper)?;
    SealedSecretStore::rotating(&dir.join("secrets.json"), key, previous_key())
}

fn secrets_on(shared: &crate::shared::Shared) -> Arc<dyn SecretStore> {
    let opened = match brand::secrets::KEY_FILE.trim() {
        "" => Err(NO_KEY.to_owned()),
        file => key::given(Path::new(file)).and_then(|key| RowSecretStore::open(shared, key, previous_key())),
    };
    match opened {
        Ok(store) => Arc::new(store),
        Err(reason) => {
            tracing::error!(%reason, "the secrets of the shared database are unusable; no key can be kept");
            Arc::new(Unkept::because(reason))
        }
    }
}

const NO_KEY: &str = "a shared database needs its secrets key in a file outside it, named by key_file in the [secrets] \
                      section of config.toml, the same on every server";

pub(crate) fn kept_on_this_machine(root: &crate::DataRoot) -> Result<Vec<(String, Secrets)>, String> {
    let Some(dir) = root.secrets() else { return Ok(Vec::new()) };
    let vault = dir.join("secrets.json");
    if !vault.is_file() {
        return Ok(Vec::new());
    }
    let mut keys = Vec::new();
    if !brand::secrets::KEY_FILE.trim().is_empty() {
        keys.push(key::given(Path::new(brand::secrets::KEY_FILE.trim()))?);
    }
    keys.extend(previous_key());
    let own = dir.join("secrets.key");
    if own.is_file() {
        let keychain = platform::keychain::SystemKeychain::new(brand::NAME);
        let keeper = if root.system_wide() { system_keeper(Some(brand::secrets::BACKEND.get()), &keychain) } else { Keeper::File };
        keys.push(key::at(&own, keeper)?);
    }
    sealed::entries_of(&vault, &keys)
}

fn previous_key() -> Option<[u8; 32]> {
    let file = brand::secrets::PREVIOUS_KEY_FILE.trim();
    if file.is_empty() {
        return None;
    }
    key::previous(Path::new(file))
}

#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    secrets: Mutex<HashMap<SecretId, Secrets>>,
}

impl SecretStore for InMemorySecretStore {
    fn get(&self, connection: SecretId) -> Result<Option<Secrets>, String> {
        Ok(self.secrets.locked().get(&connection).cloned())
    }

    fn delete(&self, connection: SecretId) -> Result<(), String> {
        self.secrets.locked().remove(&connection);
        Ok(())
    }

    fn change(&self, connection: SecretId, change: &mut Change<'_>) -> Result<(), String> {
        let mut map = self.secrets.locked();
        let mut kept = map.get(&connection).cloned();
        change(&mut kept)?;
        match kept {
            Some(secrets) => map.insert(connection, secrets),
            None => map.remove(&connection),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(store: &dyn SecretStore) -> Result<(), String> {
        store.set(SecretId::new(), &Secrets::from([("k".to_owned(), "v".to_owned())]))
    }

    #[test]
    fn a_data_folder_gets_a_sealed_file_that_keeps_what_is_set() {
        let dir = tempfile::tempdir().expect("dir");
        let store = secrets_in(Some(&dir.path().join("data")));
        assert_eq!(store.unkept(), None);
        stored(&*store).expect("kept");
        assert!(dir.path().join("data/secrets.json").is_file());
    }

    #[test]
    fn without_a_data_folder_nothing_is_kept_and_no_temporary_folder_stands_in() {
        let store = secrets_in(None);
        let reason = store.unkept().expect("says why");
        assert!(reason.contains("no data folder"), "{reason}");
        let refused = stored(&*store).expect_err("nothing pretends to be saved");
        assert_eq!(refused, format!("keys cannot be kept on this machine: {reason}"));
    }

    #[derive(Debug, Default)]
    struct Keychain {
        item: Mutex<Option<String>>,
        gone: std::sync::atomic::AtomicBool,
    }

    impl platform::keychain::Keychain for Keychain {
        fn get(&self, _: &str) -> Result<Option<String>, platform::keychain::Unreachable> {
            if self.gone.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(platform::keychain::Unreachable("locked out".to_owned()));
            }
            Ok(self.item.locked().clone())
        }

        fn set(&self, _: &str, secret: &str) -> Result<(), platform::keychain::Unreachable> {
            *self.item.locked() = Some(secret.to_owned());
            Ok(())
        }
    }

    #[test]
    fn a_vault_whose_keychain_is_gone_keeps_nothing_and_says_how_to_fall_back_to_a_file() {
        let dir = tempfile::tempdir().expect("dir");
        let keychain = Keychain::default();
        let connection = SecretId::new();
        let secrets = Secrets::from([("k".to_owned(), "v".to_owned())]);
        kept_in(Some(dir.path()), Keeper::Keychain(&keychain)).set(connection, &secrets).expect("kept");
        assert_eq!(kept_in(Some(dir.path()), Keeper::Keychain(&keychain)).get(connection), Ok(Some(secrets)));
        keychain.gone.store(true, std::sync::atomic::Ordering::SeqCst);

        let store = kept_in(Some(dir.path()), Keeper::Keychain(&keychain));

        let reason = store.unkept().expect("says why");
        assert!(reason.contains("locked out") && reason.contains(&format!("{} to file", key::CHOICE)), "{reason}");
        assert!(stored(&*store).is_err());
        assert!(
            std::fs::read_to_string(dir.path().join("secrets.json")).expect("vault").contains(&connection.to_string())
        );
    }

    #[test]
    fn unit_tests_that_open_the_system_vault_never_reach_the_real_keychain() {
        let keychain = Keychain::default();
        assert!(matches!(system_keeper(None, &keychain), Keeper::File));
    }

    #[test]
    fn a_vault_that_cannot_be_opened_says_why_instead_of_keeping_keys_in_memory() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir(dir.path().join("secrets.key")).expect("a folder where the key should be");
        let store = secrets_in(Some(dir.path()));
        let reason = store.unkept().expect("says why");
        assert!(reason.contains("secrets.key"), "{reason}");
        assert!(stored(&*store).is_err());
    }
}
