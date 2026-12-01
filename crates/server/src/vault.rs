use std::sync::Arc;

use app::{SecretStore, Secrets};
use async_trait::async_trait;
use connectors::{ActionError, Grant, TokenStore};
use domain::SecretId;
use domain::connection::ConnectionId;
use domain::provider::RefreshHold;

const GRANTS: u128 = 0x6772_616e_7473_2d63_6f6e_6e65_6374_6f72;
const LOGIC_KEY: &str = "browser logic key";
const GRANT: &str = "grant";

pub struct VaultTokens {
    secrets: Arc<dyn SecretStore>,
    together: SecretId,
}

impl std::fmt::Debug for VaultTokens {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("VaultTokens").finish_non_exhaustive()
    }
}

impl VaultTokens {
    pub fn new(secrets: Arc<dyn SecretStore>) -> VaultTokens {
        VaultTokens { secrets, together: SecretId::from_uuid(uuid::Uuid::from_u128(GRANTS)) }
    }

    fn alone(connection: &ConnectionId) -> SecretId {
        app::secret_named(GRANT, connection.as_str())
    }

    fn kept(&self, connection: &ConnectionId) -> Result<Option<String>, ActionError> {
        if self.secrets.apart()
            && let Some(mut own) = self.secrets.get(Self::alone(connection)).map_err(away)?
        {
            return Ok(own.remove(GRANT));
        }
        Ok(self.secrets.get(self.together).map_err(away)?.and_then(|mut all| all.remove(connection.as_str())))
    }

    fn forget_together(&self, connection: &ConnectionId) -> Result<(), ActionError> {
        self.secrets
            .change(self.together, &mut |all| {
                if let Some(all) = all.as_mut() {
                    all.remove(connection.as_str());
                }
                Ok(())
            })
            .map_err(away)
    }
}

fn failed(error: impl ToString) -> ActionError {
    ActionError::permanent(error.to_string())
}

fn away(error: String) -> ActionError {
    ActionError::transient(error)
}

#[async_trait]
impl TokenStore for VaultTokens {
    async fn load(&self, connection: &ConnectionId) -> Result<Option<Grant>, ActionError> {
        self.kept(connection)?.map(|text| serde_json::from_str(&text).map_err(failed)).transpose()
    }

    async fn save(&self, connection: &ConnectionId, grant: &Grant) -> Result<(), ActionError> {
        let text = serde_json::to_string(grant).map_err(failed)?;
        if self.secrets.apart() {
            let own = Secrets::from([(GRANT.to_owned(), text)]);
            return self.secrets.set(Self::alone(connection), &own).map_err(away);
        }
        self.secrets
            .update(self.together, &mut |all| {
                all.insert(connection.as_str().to_owned(), text.clone());
            })
            .map_err(away)
    }

    async fn remove(&self, connection: &ConnectionId) -> Result<(), ActionError> {
        self.forget_together(connection)?;
        if self.secrets.apart() {
            self.secrets.delete(Self::alone(connection)).map_err(away)?;
        }
        Ok(())
    }

    async fn hold(&self, connection: &ConnectionId) -> Result<Option<RefreshHold>, ActionError> {
        let (secrets, id) = (Arc::clone(&self.secrets), Self::alone(connection));
        let held = tokio::task::spawn_blocking(move || secrets.hold_for_refresh(id)).await;
        held.map_err(|error| ActionError::transient(error.to_string()))?.map_err(away)
    }
}

pub struct VaultKey(pub Arc<dyn SecretStore>);

impl crate::browser_logic::KeyShelf for VaultKey {
    fn kept_or(&self, make: &dyn Fn() -> Result<String, String>) -> Result<String, String> {
        let id = app::secret_named(LOGIC_KEY, "");
        if let Some(key) = self.0.get(id)?.and_then(|mut kept| kept.remove(LOGIC_KEY)) {
            return Ok(key);
        }
        let mut key = String::new();
        self.0.change(id, &mut |kept| {
            let kept = kept.get_or_insert_default();
            if !kept.contains_key(LOGIC_KEY) {
                kept.insert(LOGIC_KEY.to_owned(), make()?);
            }
            key = kept.get(LOGIC_KEY).cloned().unwrap_or_default();
            Ok(())
        })?;
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    use super::*;

    #[derive(Default)]
    struct Rows {
        kept: Mutex<HashMap<SecretId, Secrets>>,
        fails: std::sync::atomic::AtomicBool,
    }

    impl SecretStore for Rows {
        fn get(&self, id: SecretId) -> Result<Option<Secrets>, String> {
            if self.fails.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("the database is away".to_owned());
            }
            Ok(self.kept.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned())
        }
        fn delete(&self, id: SecretId) -> Result<(), String> {
            self.kept.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
            Ok(())
        }
        fn change(&self, id: SecretId, change: &mut app::SecretChange<'_>) -> Result<(), String> {
            let mut all = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            let mut kept = all.get(&id).cloned();
            change(&mut kept)?;
            if let Some(kept) = kept {
                all.insert(id, kept);
            }
            Ok(())
        }
        fn apart(&self) -> bool {
            true
        }
    }

    async fn kept_and_removed(secrets: Arc<dyn SecretStore>) {
        let vault = VaultTokens::new(Arc::clone(&secrets));
        let id = ConnectionId::from("c1");
        assert_eq!(vault.load(&id).await, Ok(None));
        vault.save(&id, &Grant::bearer("t")).await.expect("saved");
        let again = VaultTokens::new(secrets);
        assert_eq!(again.load(&id).await, Ok(Some(Grant::bearer("t"))));
        again.remove(&id).await.expect("removed");
        assert_eq!(again.load(&id).await, Ok(None));
    }

    #[tokio::test]
    async fn grants_are_kept_in_the_app_s_vault_per_connection() {
        kept_and_removed(Arc::new(app::InMemorySecretStore::default())).await;
        kept_and_removed(Arc::new(Rows::default())).await;
    }

    #[tokio::test]
    async fn a_vault_of_rows_keeps_one_row_per_connection_and_still_reads_the_ones_kept_together() {
        let rows = Arc::new(Rows::default());
        let vault = VaultTokens::new(Arc::clone(&rows) as Arc<dyn SecretStore>);
        let (one, two) = (ConnectionId::from("c1"), ConnectionId::from("c2"));
        let text = serde_json::to_string(&Grant::bearer("together")).expect("json");
        rows.set(vault.together, &Secrets::from([("c1".into(), text.clone()), ("c2".into(), text)])).expect("set");
        assert_eq!(vault.load(&one).await, Ok(Some(Grant::bearer("together"))));
        vault.save(&one, &Grant::bearer("apart")).await.expect("saved");
        assert_eq!(vault.load(&one).await, Ok(Some(Grant::bearer("apart"))));
        assert_eq!(rows.kept.lock().unwrap_or_else(PoisonError::into_inner).len(), 2);
        vault.remove(&one).await.expect("removed");
        assert_eq!(vault.load(&one).await, Ok(None), "the one kept together does not come back");
        assert_eq!(vault.load(&two).await, Ok(Some(Grant::bearer("together"))));
    }

    #[test]
    fn the_key_that_signs_the_browser_logic_is_made_once_for_every_server() {
        use crate::browser_logic::KeyShelf;
        let rows: Arc<dyn SecretStore> = Arc::new(Rows::default());
        let (one, two) = (VaultKey(Arc::clone(&rows)), VaultKey(rows));
        assert!(one.kept_or(&|| Err("no key".to_owned())).is_err());
        assert_eq!(one.kept_or(&|| Ok("first".to_owned())), Ok("first".to_owned()));
        assert_eq!(two.kept_or(&|| Ok("second".to_owned())), Ok("first".to_owned()));
    }

    #[tokio::test]
    async fn a_vault_that_cannot_be_read_is_a_failure_to_try_again_and_not_a_sign_in_that_is_gone() {
        let rows = Arc::new(Rows::default());
        rows.fails.store(true, std::sync::atomic::Ordering::SeqCst);
        let vault = VaultTokens::new(rows);
        let refused = vault.load(&ConnectionId::from("c1")).await.map_err(|error| error.class);
        assert_eq!(refused, Err(connectors::ErrorClass::Transient));
    }
}
