pub mod api;
mod catalog;
mod client;
mod data_root;
mod db;
mod degraded;
mod dirs;
mod engine;
mod extensions;
mod features;
mod handler;
pub mod here;
mod homes;
mod keyed;
mod mcp_auth;
mod plugin_layers;
mod prepare;
mod providers;
mod routing;
mod secrets;
mod services;
mod spoken;
mod sessions;
mod settings;
mod shared;

pub use agent_engine::meter::estimate as estimated_cost;
pub use llm_providers::day_at;
pub use agent_engine::labels;
pub use agent_engine::tools::env_secrets;
pub use agent_engine::tools::persisted::SPACE as SAVED_RESULTS;
pub use agent_engine::policy_gate;
pub use agent_engine::spend_sink::install as install_spend;
pub use providers::gate::{account_shown, holder as way_holder, install as install_ai_gate, shared as way_shared, way_shown, within_policy};
pub use agent_engine::prompt::output_style::{OutputStyle, all as output_styles};
pub use api::{Backend, BackendError, BackgroundJob, ClientCommand, Envelope, Reply, RequestId, ServerEvent, Wake};
pub(crate) use catalog::SessionCatalog;
pub use client::{Builder, Client, Error, Headless, Link, Run, RunControl, Session, SignedIn};
pub(crate) use data_root::DataRoot;
pub(crate) use degraded::Degraded;
pub use dirs::project_key;
pub use domain::provider::{ModelProvider, ProviderSummary};
pub use domain::{
    AgentAsk, AskId, AskKind, Decision, Effort, EngineEvent, ModelOption as Model, PermissionMode, SessionId,
};
pub use features::history::Readers;
pub use shared::import::TABLES as IMPORTED_TABLES;
pub use features::memory::{ApplicationOf, ApplicationRef, MemoryShelf, Viewer};
pub use handler::local::LocalBackend;
pub use homes::Homes;
pub(crate) use homes::OwnerHome;
pub use keyed::{KeyedEngine, Watcher};
pub use llm_providers::{efforts, logo, maker};
pub(crate) use mcp_auth::McpAuth;
pub use providers::routing::{AiRouting, RoutingAccount, install as install_ai_routing};
pub use providers::{InMemoryProviderStore, ModelProviders};
pub use secrets::{Change as SecretChange, InMemorySecretStore, SecretStore, Secrets, secret_named};

pub mod team {
    pub use agent_engine::team::{Me, Team};
}
pub use shared::SESSION as SESSION_CLAIM;
pub use services::{BrowserAsk, BrowserMcp, ConnectedMcp, ConnectorAsk, ConnectorMcp, LocalServices};
pub use spoken::{Spoken, wake_again};
pub use settings::{SettingsError, SettingsStore};

pub fn keeps_locals(provider: ModelProvider) -> bool {
    llm_providers::providers::find(provider).is_some_and(llm_providers::Provider::keeps_locals)
}

pub fn provider_fields(provider: ModelProvider, language: domain::Language) -> serde_json::Value {
    llm_providers::providers::find(provider).map_or(serde_json::Value::Null, |found| found.fields(language))
}

pub fn provider_holder(provider: ModelProvider) -> Option<&'static str> {
    llm_providers::providers::find(provider).and_then(|found| found.holder())
}

pub fn provider_shared(provider: ModelProvider) -> bool {
    llm_providers::providers::find(provider).is_some_and(|found| found.shared())
}

pub fn provider_ways(provider: ModelProvider, language: domain::Language) -> serde_json::Value {
    llm_providers::providers::find(provider).map_or(serde_json::Value::Null, |found| found.ways(language))
}

pub fn stop_provider_processes() {
    llm_providers::scripted::stop_processes();
}

pub fn reload_providers() -> usize {
    llm_providers::providers::reload()
}
