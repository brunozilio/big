mod account;
mod accounts;
mod catalog;
pub mod gate;
mod limits;
mod listed;
mod locals;
mod port;
pub(crate) mod redirect;
pub mod routing;
mod signing;
mod store;
mod tallies;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use platform::sync::Locked;

use crate::api::{ProviderEvent, Reply};
use domain::SecretId;
use domain::provider::{ModelProvider, ProviderAccount, ProviderBook, ProviderKey, clean_key, key_hint};
use llm_providers::Config;

pub use self::account::{BrowserSignIn, SignIn};
pub(crate) use self::locals::local_models;
pub use self::catalog::{ModelCatalog, ProviderCatalog};
pub use self::port::{Ports, SystemPorts};
pub(crate) use self::store::{DbProviderStore, PROVIDERS};
pub(crate) use self::tallies::{DbTallies, InMemoryTallies, Tallies};
pub use self::store::{FileProviderStore, InMemoryProviderStore, ProviderStore};
use crate::secrets::SecretStore;

const UNKNOWN_SLOT: u128 = 0x7072_6f76_6964_6572_ffff_ffff_ffff_ffff;

pub(crate) fn secret_id(provider: ModelProvider) -> SecretId {
    let slot = agent_engine::providers::find(provider).map_or(UNKNOWN_SLOT, |known| known.slot());
    SecretId::from_uuid(uuid::Uuid::from_u128(slot))
}

pub(crate) fn slot(provider: ModelProvider, account: &str) -> SecretId {
    match uuid::Uuid::parse_str(account) {
        Ok(id) if !account.is_empty() => SecretId::from_uuid(id),
        _ => secret_id(provider),
    }
}

type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

#[derive(Clone)]
pub struct ModelProviders {
    store: Arc<dyn ProviderStore>,
    secrets: Arc<dyn SecretStore>,
    sign_in: Arc<dyn SignIn>,
    ports: Arc<dyn Ports>,
    catalog: Arc<dyn ModelCatalog>,
    last: Arc<Mutex<Option<ProviderBook>>>,
    lock: Arc<Mutex<()>>,
    in_flight: Arc<Mutex<HashMap<ModelProvider, Arc<signing::InFlight>>>>,
    clock: Clock,
    tallies: Arc<dyn Tallies>,
    models: routing::Models,
    listed: listed::Listed,
}

impl std::fmt::Debug for ModelProviders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelProviders").finish_non_exhaustive()
    }
}

fn system_clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl ModelProviders {
    pub fn new(store: Arc<dyn ProviderStore>, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            secrets,
            sign_in: Arc::new(BrowserSignIn),
            ports: Arc::new(SystemPorts),
            catalog: Arc::new(ProviderCatalog),
            last: Arc::default(),
            lock: Arc::default(),
            in_flight: Arc::default(),
            clock: Arc::new(system_clock),
            tallies: Arc::new(InMemoryTallies::default()),
            models: Arc::default(),
            listed: Arc::default(),
        }
    }

    pub fn system() -> Self {
        let stores = crate::DataRoot::system().stores();
        Self::new(stores.providers, stores.secrets)
    }

    pub fn with_secrets(mut self, secrets: Arc<dyn SecretStore>) -> Self {
        self.secrets = secrets;
        self
    }

    pub fn with_store(mut self, store: Arc<dyn ProviderStore>) -> Self {
        self.store = store;
        self
    }

    pub(crate) fn with_tallies(mut self, tallies: Arc<dyn Tallies>) -> Self {
        self.tallies = tallies;
        self
    }

    fn checked_book(&self) -> Result<ProviderBook, String> {
        let book = self.store.load().map_err(|error| format!("the AI accounts could not be read: {error}"))?;
        *self.last.locked() = Some(book.clone());
        Ok(book)
    }

    fn book(&self) -> ProviderBook {
        self.checked_book().unwrap_or_else(|error| {
            tracing::warn!(%error, "going on with the AI accounts as they were last read");
            self.last.locked().clone().unwrap_or_default()
        })
    }

    pub fn with_sign_in(mut self, sign_in: Arc<dyn SignIn>) -> Self {
        self.sign_in = sign_in;
        self
    }

    pub fn with_ports(mut self, ports: Arc<dyn Ports>) -> Self {
        self.ports = ports;
        self
    }

    pub fn with_catalog(mut self, catalog: Arc<dyn ModelCatalog>) -> Self {
        self.catalog = catalog;
        self
    }

    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    pub fn list(&self) -> Reply {
        let mut providers = self.book().summaries(agent_engine::providers::infos());
        for summary in &mut providers {
            let provider = summary.provider;
            for account in summary.accounts.iter_mut().chain(summary.account.as_mut()) {
                account.way = self.way_of(provider, account);
            }
        }
        Reply::Providers(ProviderEvent::Listed { providers })
    }

    pub fn connect(&self, provider: ModelProvider, raw: &str) -> Reply {
        let kept = self.secrets.unkept().map_or(Ok(()), |reason| Err(crate::secrets::refusal(&reason)));
        let result = kept
            .and_then(|()| self.parse(provider, raw))
            .and_then(|(config, label)| self.keep(provider, label, &config));
        self.answer(provider, result)
    }

    pub fn connect_way(&self, provider: ModelProvider, method: Option<&str>, fields: &serde_json::Value) -> Reply {
        let Some(method) = method.filter(|method| !method.is_empty()) else {
            return self.connect(provider, fields["key"].as_str().unwrap_or_default());
        };
        let kept = self.secrets.unkept().map_or(Ok(()), |reason| Err(crate::secrets::refusal(&reason)));
        let result = kept.and_then(|()| self.pasted(provider, method, fields)).and_then(|config| {
            let label = if config.api_key.is_empty() {
                agent_engine::providers::name(provider)
            } else {
                key_hint(&config.api_key)
            };
            self.keep(provider, label, &config)
        });
        self.answer(provider, result)
    }

    fn pasted(&self, provider: ModelProvider, method: &str, fields: &serde_json::Value) -> Result<Config, String> {
        let provider = agent_engine::providers::get(provider).map_err(|e| e.to_string())?;
        let config = provider.pasted(method, fields).map_err(|e| e.to_string())?;
        config.validate(provider).map_err(|e| e.to_string())?;
        Ok(config)
    }

    fn parse(&self, provider: ModelProvider, raw: &str) -> Result<(Config, String), String> {
        let provider = agent_engine::providers::get(provider).map_err(|e| e.to_string())?;
        if provider.access().subscription() {
            let config = Config::parse(provider, raw).map_err(|e| e.to_string())?;
            return Ok((config, provider.name().to_owned()));
        }
        let key = clean_key(raw).map_err(|problem| problem.to_string())?;
        let config = Config { api_key: key.clone(), ..Config::default() };
        config.validate(provider).map_err(|e| e.to_string())?;
        Ok((config, key_hint(&key)))
    }

    pub fn key(&self, provider: ModelProvider) -> Result<ProviderKey, String> {
        let Some(id) = self.checked_book()?.get(provider).map(|account| account.id.clone()) else {
            return Err(format!("{} is not connected", agent_engine::providers::name(provider)));
        };
        self.account_key(provider, &id)
    }

    fn account_key(&self, provider: ModelProvider, id: &str) -> Result<ProviderKey, String> {
        use domain::provider::ProviderKeyStore;
        let source = Arc::new(account::AccountStore {
            secrets: self.secrets.clone(),
            slot: slot(provider, id),
            provider,
            book: Arc::clone(&self.store),
            account: id.to_owned(),
        });
        Ok(ProviderKey::new(source.load()?).with_store(source))
    }

    fn now(&self) -> i64 {
        i64::try_from((self.clock)()).unwrap_or(i64::MAX)
    }

    fn keep(&self, provider: ModelProvider, label: String, config: &Config) -> Result<(), String> {
        let _guard = self.lock.locked();
        let label = accounts::identity(config, &agent_engine::providers::name(provider))
            .unwrap_or_else(|| accounts::unnamed(config, label, self.book().accounts(provider).len()));
        let (id, label) = self.place(provider, &label, config);
        self.secrets.set(slot(provider, &id), &account::secrets(config)?)?;
        let handle = uuid::Uuid::new_v4().to_string();
        let account =
            ProviderAccount { label, since_unix: self.now(), id, lapsed: false, way: config.method.clone(), handle };
        self.store
            .update(&mut |book| {
                book.connect(provider, account.clone());
            })
            .map_err(|error| error.to_string())
    }

    fn answer(&self, provider: ModelProvider, result: Result<(), String>) -> Reply {
        match result {
            Ok(()) => self.list(),
            Err(message) => {
                tracing::warn!(%message, ?provider, "model provider command failed");
                Reply::Providers(ProviderEvent::Failed { provider, message })
            }
        }
    }
}

#[cfg(test)]
mod tests;
