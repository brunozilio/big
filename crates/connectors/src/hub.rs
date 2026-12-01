use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use domain::Language;
use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use domain::origin::{Attribution, Origin};
use domain::redact::Redactor;
use serde_json::{Map, Value};

use crate::calls::{CallSink, Called};
use crate::catalog::EventSpec;
use crate::descriptor::{AlternateAuth, Presentation, ProviderDescriptor};
use crate::error::{ActionError, ErrorClass, RECONNECT};
use crate::http::Http;
use crate::limiter::{Metered, RateLimiter};
use crate::oauth::TokenKeeper;
use crate::provider::{AccountOption, Credentials, EventBatch, Provider, SettingsSink, unknown_action};
use crate::providers;

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) provider: Arc<dyn Provider>,
    pub(crate) descriptor: ProviderDescriptor,
    pub(crate) events: Vec<EventSpec>,
    alternatives: Vec<AlternateAuth>,
}

#[derive(Debug)]
pub struct Connectors {
    entries: std::sync::RwLock<&'static [Entry]>,
    http: Arc<dyn Http>,
    keeper: TokenKeeper,
    limiter: RateLimiter,
    learned: Mutex<HashMap<ConnectionId, Learned>>,
    sink: Option<Arc<dyn SettingsSink>>,
    calls: Option<Arc<dyn CallSink>>,
    redactor: Arc<Redactor>,
}

pub const POLL: &str = "events.poll";

fn present(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

#[derive(Clone)]
struct Learned {
    token: String,
    settings: Value,
}

impl std::fmt::Debug for Learned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Learned").field("settings", &self.settings).finish_non_exhaustive()
    }
}

fn has(settings: &Value, name: &str) -> bool {
    present(settings.get(name))
}

pub fn filled(settings: &Value, extra: &Value) -> Value {
    let mut merged: Map<String, Value> = settings.as_object().cloned().unwrap_or_default();
    for (key, value) in extra.as_object().into_iter().flatten() {
        if !present(merged.get(key)) && present(Some(value)) {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

impl Connectors {
    pub fn new(http: Arc<dyn Http>, keeper: TokenKeeper) -> Connectors {
        Connectors::from_providers(providers::all(), http, keeper)
    }

    pub fn with_providers(providers: &[&'static dyn Provider], http: Arc<dyn Http>, keeper: TokenKeeper) -> Connectors {
        let shared = providers.iter().map(|provider| Arc::new(providers::Shared(*provider)) as Arc<dyn Provider>);
        Connectors::from_providers(shared.collect(), http, keeper)
    }

    fn entries_of(providers: Vec<Arc<dyn Provider>>) -> &'static [Entry] {
        let entries: Vec<Entry> = providers
            .into_iter()
            .map(|provider| Entry {
                descriptor: provider.descriptor(),
                events: provider.catalog(Language::default()),
                alternatives: provider.alternatives(Language::default()),
                provider,
            })
            .collect();
        Box::leak(entries.into_boxed_slice())
    }

    pub(crate) fn listed(&self) -> &'static [Entry] {
        *self.entries.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn reload(&self) -> usize {
        let former: Vec<Arc<dyn Provider>> = self.listed().iter().map(|entry| Arc::clone(&entry.provider)).collect();
        let fresh = Connectors::entries_of(crate::scripted::discover_again(&former));
        *self.entries.write().unwrap_or_else(PoisonError::into_inner) = fresh;
        fresh.len()
    }

    pub fn from_providers(providers: Vec<Arc<dyn Provider>>, http: Arc<dyn Http>, keeper: TokenKeeper) -> Connectors {
        let entries = Connectors::entries_of(providers);
        let redactor = crate::redaction::redactor(entries.iter().map(|entry| entry.provider.as_ref()));
        Connectors {
            entries: std::sync::RwLock::new(entries),
            http,
            keeper,
            limiter: RateLimiter::new(),
            learned: Mutex::default(),
            sink: None,
            calls: None,
            redactor,
        }
    }

    pub fn with_sink(mut self, sink: Arc<dyn SettingsSink>) -> Connectors {
        self.sink = Some(sink);
        self
    }

    pub fn with_limiter(mut self, limiter: RateLimiter) -> Connectors {
        self.limiter = limiter;
        self
    }

    pub fn with_calls(mut self, calls: Arc<dyn CallSink>) -> Connectors {
        self.calls = Some(calls);
        self
    }

    pub fn chooses(&self, key: &ProviderKey) -> Vec<String> {
        self.entry(key).map(|entry| entry.provider.chooses()).unwrap_or_default()
    }

    pub fn requires(&self, key: &ProviderKey) -> domain::data_policy::Requires {
        self.entry(key).map(|entry| entry.provider.requires()).unwrap_or_default()
    }

    pub fn call_label(&self, action: &str, args: &Value) -> Option<String> {
        let specs = self.descriptors().into_iter().flat_map(|descriptor| descriptor.actions.iter());
        let mut declared = specs.filter(|spec| spec.name == action && !spec.label.is_empty());
        declared.find_map(|spec| spec.named(args))
    }

    pub fn descriptors(&self) -> Vec<&ProviderDescriptor> {
        self.listed().iter().map(|entry| &entry.descriptor).collect()
    }

    pub fn descriptor(&self, key: &ProviderKey) -> Result<&ProviderDescriptor, ActionError> {
        self.entry(key).map(|entry| &entry.descriptor)
    }

    pub fn offered(&self, key: &ProviderKey, method: Option<&str>) -> Result<ProviderDescriptor, ActionError> {
        self.entry(key).map(|entry| entry.descriptor.narrowed(entry.provider.offered(method).as_ref()))
    }

    pub async fn method(&self, connection: &ConnectionId) -> Option<String> {
        self.keeper.store().load(connection).await.ok().flatten().and_then(|grant| grant.method)
    }

    pub async fn signed_by(&self, connection: &ConnectionId) -> Result<Option<String>, ActionError> {
        Ok(self.keeper.store().load(connection).await?.and_then(|grant| grant.method))
    }

    pub async fn offered_to(&self, connection: &Connection) -> Result<ProviderDescriptor, ActionError> {
        let method = self.signed_by(&connection.id).await?;
        self.offered(&connection.provider, method.as_deref())
    }

    pub fn presentation(&self, key: &ProviderKey, language: Language) -> Result<Presentation, ActionError> {
        self.entry(key).map(|entry| entry.provider.presentation(language))
    }

    pub fn alternatives(&self, key: &ProviderKey, language: Language) -> Result<Vec<AlternateAuth>, ActionError> {
        self.entry(key).map(|entry| entry.provider.alternatives(language))
    }

    pub fn credential(&self, key: &ProviderKey) -> Result<crate::ownership::Credential, ActionError> {
        self.entry(key).map(|entry| crate::ownership::Credential::of(&entry.descriptor.auth, entry.provider.holder()))
    }

    pub fn held(&self, key: &ProviderKey) -> Result<crate::ownership::Held, ActionError> {
        self.entry(key).map(|entry| {
            crate::ownership::Held::of(&entry.descriptor.auth, entry.provider.holder(), entry.provider.shared())
        })
    }

    pub fn told(&self, key: &ProviderKey, language: Language, text: &str) -> String {
        let said = self.entry(key).ok().and_then(|entry| entry.provider.messages(language).remove(text));
        said.unwrap_or_else(|| text.to_owned())
    }

    pub fn with_redactor(mut self, redactor: Arc<Redactor>) -> Connectors {
        self.redactor = redactor;
        self
    }

    pub fn redactor(&self) -> Arc<Redactor> {
        Arc::clone(&self.redactor)
    }

    pub fn http(&self) -> &dyn Http {
        self.http.as_ref()
    }

    pub fn keeper(&self) -> &TokenKeeper {
        &self.keeper
    }

    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    pub(crate) fn entry(&self, key: &ProviderKey) -> Result<&Entry, ActionError> {
        self.listed()
            .iter()
            .find(|entry| &entry.descriptor.key == key)
            .ok_or_else(|| ActionError::permanent(format!("no provider is registered as `{key}`")))
    }

    async fn completed(&self, entry: &Entry, connection: &Connection, settings: &Value) -> Value {
        let settings = settings.clone();
        let chooses = entry.provider.chooses();
        if chooses.iter().all(|name| has(&settings, name)) {
            return settings;
        }
        let Ok(creds) = self.credentials(entry, connection, &settings).await else { return settings };
        let learned = self.learned.lock().unwrap_or_else(PoisonError::into_inner).get(&connection.id).cloned();
        if let Some(learned) = learned.filter(|learned| learned.token == creds.access_token) {
            return filled(&settings, &learned.settings);
        }
        let metered = Metered { inner: self.http.as_ref(), limiter: &self.limiter, connection: &connection.id };
        let options = entry.provider.accounts(&metered, &creds).await.unwrap_or_default();
        let [only] = options.as_slice() else { return settings };
        if !chooses.iter().all(|name| has(&only.settings, name)) {
            return settings;
        }
        let settings = filled(&settings, &only.settings);
        let learned = Learned { token: creds.access_token.clone(), settings: settings.clone() };
        self.learned.lock().unwrap_or_else(PoisonError::into_inner).insert(connection.id.clone(), learned);
        if let Some(sink) = &self.sink {
            sink.learned(&connection.id, &settings);
        }
        settings
    }

    async fn credentials(
        &self,
        entry: &Entry,
        connection: &Connection,
        settings: &Value,
    ) -> Result<Credentials, ActionError> {
        let token = self.keeper.access_token_of(&connection.id, &entry.descriptor.auth, &entry.alternatives).await?;
        Ok(Credentials::new(&connection.id, &token, settings.clone()).by(self.method(&connection.id).await))
    }

    pub fn identity(&self, key: &ProviderKey, settings: &Value) -> Result<domain::client::ClientIdentity, ActionError> {
        self.entry(key)?.provider.identity(settings)
    }

    pub async fn access_token(&self, connection: &Connection) -> Result<String, ActionError> {
        let entry = self.entry(&connection.provider)?;
        self.keeper.access_token_of(&connection.id, &entry.descriptor.auth, &entry.alternatives).await
    }

    pub async fn call(
        &self,
        connection: &Connection,
        settings: &Value,
        action: &str,
        args: &Value,
        idempotency_key: &str,
    ) -> Result<Value, ActionError> {
        self.call_for(None, connection, settings, action, args, idempotency_key).await
    }

    pub async fn call_for(
        &self,
        attribution: Option<&Attribution>,
        connection: &Connection,
        settings: &Value,
        action: &str,
        args: &Value,
        idempotency_key: &str,
    ) -> Result<Value, ActionError> {
        let entry = self.entry(&connection.provider)?;
        let offered = entry.provider.offered(self.signed_by(&connection.id).await?.as_deref());
        let spec = match &offered {
            Some(way) => way.action(action),
            None => entry.descriptor.action(action),
        };
        let spec = spec.ok_or_else(|| unknown_action(action))?;
        let capability = Capability::of_action(action).ok_or_else(|| unknown_action(action))?;
        if !connection.offers(&capability) {
            return Err(ActionError::permanent(format!(
                "the connection `{}` does not offer `{capability}`",
                connection.id
            )));
        }
        if let Some(missing) = spec.missing(args) {
            return Err(ActionError::missing(&missing));
        }
        crate::redaction::guarded(&self.redactor, spec, args)?;
        let settings = self.completed(entry, connection, settings).await;
        let mut creds = self.credentials(entry, connection, &settings).await?;
        let metered = Metered { inner: self.http.as_ref(), limiter: &self.limiter, connection: &connection.id };
        let first = entry.provider.call(&metered, &creds, action, args, idempotency_key).await;
        let result = match first {
            Err(error)
                if error.class == ErrorClass::Auth && !error.message.starts_with(RECONNECT) && !error.needs_login() =>
            {
                creds.access_token = self
                    .keeper
                    .refreshed_of(&connection.id, &entry.descriptor.auth, &entry.alternatives, &creds.access_token)
                    .await?;
                entry.provider.call(&metered, &creds, action, args, idempotency_key).await
            }
            other => other,
        };
        if let Err(error) = &result {
            self.limiter.learn(&connection.id, error);
        }
        self.counted(connection, action, attribution, result.is_ok());
        result.map(|value| crate::references::decorated(&spec.reference, args, connection.id.as_str(), value))
    }

    fn counted(&self, connection: &Connection, action: &str, attribution: Option<&Attribution>, ok: bool) {
        if let Some(calls) = &self.calls {
            let provider = &connection.provider;
            calls.called(&Called { connection: &connection.id, provider, action, attribution, ok });
        }
    }

    pub async fn poll(
        &self,
        connection: &Connection,
        settings: &Value,
        cursor: Option<&str>,
        watch: &[String],
    ) -> Result<Option<EventBatch>, ActionError> {
        let entry = self.entry(&connection.provider)?;
        let Some(source) = entry.provider.events() else { return Ok(None) };
        let settings = self.completed(entry, connection, settings).await;
        let creds = self.credentials(entry, connection, &settings).await?;
        let metered = Metered { inner: self.http.as_ref(), limiter: &self.limiter, connection: &connection.id };
        let polled = source.poll(&metered, &creds, cursor, watch).await;
        let trigger = Attribution { origin: Origin::Trigger, ..Attribution::default() };
        self.counted(connection, POLL, Some(&trigger), polled.is_ok());
        let mut batch = polled.inspect_err(|error| self.limiter.learn(&connection.id, error))?;
        batch.events.iter_mut().for_each(|event| entry.named(event));
        let offered = entry.provider.offered(self.method(&connection.id).await.as_deref());
        let by_way = |capability: &Capability| offered.as_ref().is_none_or(|way| way.capabilities.contains(capability));
        batch.events.retain(|event| connection.offers(&event.capability) && by_way(&event.capability));
        Ok(Some(batch))
    }

    pub async fn accounts(&self, connection: &Connection, settings: &Value) -> Result<Vec<AccountOption>, ActionError> {
        let entry = self.entry(&connection.provider)?;
        let creds = self.credentials(entry, connection, settings).await?;
        let metered = Metered { inner: self.http.as_ref(), limiter: &self.limiter, connection: &connection.id };
        entry.provider.accounts(&metered, &creds).await
    }
}

mod catalog;
pub use catalog::Catalogued;

#[cfg(test)]
mod tests;
