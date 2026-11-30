extern crate self as llm_providers;

pub mod added_tools;
pub mod batch;
pub mod catalog;
mod config;
mod data_handling;
pub mod limits;
pub mod locals;
pub mod model;
pub mod oauth;
mod owners;
pub mod prices;
pub mod providers;
pub mod request;
pub mod scripted;
pub mod sign_in;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod transcript;
pub mod ways;
pub mod web_search;

pub use owners::{
    Asked, EFFORTS, efforts, later_discount, logo, maker, owner, owns, price_date, priced, priced_cache_write,
    priced_modality, priced_way, search_price, serves,
};
pub use prices::{Day, day_at, today};

use domain::{Access, ModelOption};
use serde_json::Value;

pub use catalog::{Call, Page};
pub use config::Config;
pub use oauth::{TokenRequest, Tokens};
pub use sign_in::Host;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("not signed in: {0}")]
    Unauthorized(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the sign-in callback port {0} is already in use by another app")]
    PortInUse(u16),
}

#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
pub struct Refusal {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub retry_after_ms: Option<f64>,
}

pub trait Provider: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn label(&self) -> &'static str {
        self.name()
    }
    fn logo(&self) -> &'static str {
        ""
    }
    fn access(&self) -> Access;
    fn rank(&self) -> u8;
    fn slot(&self) -> u128;
    fn window(&self) -> u64;
    fn base(&self, config: &Config) -> String;
    fn headers(&self, config: &Config) -> Vec<(String, String)>;
    fn catalog(&self, config: &Config, after: &str) -> Call;
    fn page(&self, config: &Config, value: &Value) -> Result<Page, ProviderError>;

    fn bare(&self, raw: &str) -> Config {
        Config { api_key: raw.trim().to_owned(), ..Config::default() }
    }

    fn check(&self, _config: &Config) -> Result<(), ProviderError> {
        Ok(())
    }

    fn fields(&self, _language: domain::Language) -> Value {
        Value::Null
    }

    fn holder(&self) -> Option<&'static str> {
        None
    }

    fn shared(&self) -> bool {
        false
    }

    fn ways(&self, _language: domain::Language) -> Value {
        Value::Null
    }

    fn pasted(&self, method: &str, _fields: &Value) -> Result<Config, ProviderError> {
        Err(ProviderError::Invalid(format!("{} has no way to sign in called {method}", self.name())))
    }

    fn owns(&self) -> &[&'static str] {
        &[]
    }

    fn makers(&self) -> &[(&'static str, &'static str)] {
        &[]
    }

    fn alias(&self, _name: &str) -> Option<&'static str> {
        None
    }

    fn serves(&self, model: &str) -> bool {
        serves(self, model)
    }

    fn tier_model(&self, _tier: &str) -> Option<&'static str> {
        None
    }

    fn catalog_tiers(&self) -> bool {
        false
    }

    fn tier_pick(&self, _tier: (&str, Option<&str>), _way: &str, _models: &[ModelOption]) -> Option<String> {
        None
    }

    fn warms(&self) -> bool {
        false
    }

    fn warm(&self, _model: &str, _config: &Config, _host: &dyn Host) -> Result<(), ProviderError> {
        Ok(())
    }

    fn keeps_locals(&self) -> bool {
        false
    }

    fn locals(&self, _language: domain::Language) -> Vec<locals::Local> {
        Vec::new()
    }

    fn resume_local(&self, _key: &str, _config: &Config, _host: &dyn Host) -> Result<(), ProviderError> {
        Err(ProviderError::Invalid(format!("{} keeps no models on this machine", self.name())))
    }

    fn remove_local(&self, _key: &str) -> Result<(), ProviderError> {
        Err(ProviderError::Invalid(format!("{} keeps no models on this machine", self.name())))
    }

    fn serves_listed(&self) -> bool {
        false
    }

    fn way_billing(&self, _method: &str) -> Option<&ways::WayBilling> {
        None
    }

    fn main_way_name(&self, _language: domain::Language) -> Option<String> {
        None
    }

    fn handling(&self, _model: &str) -> domain::data_policy::Handling {
        domain::data_policy::Handling::default()
    }

    fn later_discount(&self) -> Option<f64> {
        None
    }

    fn prices(&self) -> &prices::Prices {
        &prices::NONE
    }

    fn price_name(&self, model: &str) -> String {
        model.rsplit(':').next().unwrap_or(model).to_owned()
    }

    fn account_name(&self, account: &str) -> String {
        account.to_owned()
    }

    fn account_key(&self, _config: &Config) -> Option<String> {
        None
    }

    fn price_date(&self) -> &'static str {
        ""
    }

    fn basis(&self) -> domain::billing::Basis {
        if self.access().subscription() { domain::billing::Basis::Subscription } else { domain::billing::Basis::Api }
    }

    fn search_price(&self) -> Option<u64> {
        None
    }

    fn batches(&self) -> bool {
        false
    }

    fn batch(&self, step: &str, _input: Value) -> Result<Value, ProviderError> {
        Err(ProviderError::Invalid(format!("{} has no {step} for batches", self.name())))
    }

    fn search(&self, _config: &Config, _query: &str) -> Option<Call> {
        None
    }

    fn limits(&self, _config: &Config) -> Option<Call> {
        None
    }

    fn windows(
        &self,
        _value: &Value,
        _language: domain::Language,
    ) -> Result<domain::billing::PlanUsage, ProviderError> {
        Err(ProviderError::Invalid(format!("{} does not report plan limits", self.name())))
    }

    fn hits(&self, _value: &Value) -> Result<Vec<web_search::Hit>, ProviderError> {
        Err(ProviderError::Invalid(format!("{} has no web search of its own", self.name())))
    }

    fn retries_after_refresh(&self, _status: u16) -> bool {
        false
    }

    fn classify(&self, _status: u16, _headers: &[(String, String)], _body: &str) -> Option<Refusal> {
        None
    }

    fn framing(&self) -> &'static str {
        "ndjson"
    }

    fn encode(&self, _input: Value) -> Result<Value, ProviderError> {
        Err(ProviderError::Invalid(format!("{} does not encode turns", self.name())))
    }

    fn frame(&self, _input: Value) -> Result<Value, ProviderError> {
        Err(ProviderError::Invalid(format!("{} does not read stream frames", self.name())))
    }

    fn finish(&self, _config: &Config, models: Vec<ModelOption>) -> Vec<ModelOption> {
        models
    }

    fn refresh(&self, _previous: &Tokens) -> Option<TokenRequest> {
        None
    }

    fn tokens(
        &self,
        status: u16,
        _body: &str,
        _previous: Option<&Tokens>,
        _now: jiff::Timestamp,
    ) -> Result<Tokens, ProviderError> {
        Err(ProviderError::Unauthorized(format!("{} returned HTTP {status} and keeps no tokens", self.name())))
    }

    fn sign_in(&self, _host: &dyn Host) -> Result<Config, ProviderError> {
        Err(ProviderError::Invalid(format!("{} connects with an API key", self.name())))
    }
}

pub fn id(provider: &dyn Provider) -> domain::ModelProvider {
    domain::ModelProvider::new(provider.id())
}

