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
mod homes;
mod keyed;
mod mcp_auth;
mod plugin_layers;
mod prepare;
mod providers;
mod routing;
mod secrets;
mod services;
mod sessions;
mod settings;

pub use agent_engine::meter::estimate as estimated_cost;
pub use llm_providers::day_at;
pub use agent_engine::labels;
pub use agent_engine::tools::env_secrets;
pub use agent_engine::policy_gate;
pub use agent_engine::spend_sink::install as install_spend;
pub use providers::gate::{account_shown, holder as way_holder, install as install_ai_gate, shared as way_shared, way_shown, within_policy};
pub use agent_engine::prompt::output_style::{OutputStyle, all as output_styles};
pub use api::{Backend, BackendError, BackgroundJob, Wake};
pub(crate) use catalog::SessionCatalog;
pub use client::{Builder, Client, Error, Headless, Run, RunControl, Session, SignedIn};
pub(crate) use data_root::DataRoot;
pub(crate) use degraded::Degraded;
pub use dirs::project_key;
pub use domain::provider::{ModelProvider, ProviderSummary};
pub use domain::{
    AgentAsk, AskId, AskKind, Decision, Effort, EngineEvent, ModelOption as Model, PermissionMode, SessionId,
};
pub use features::memory::{ApplicationOf, ApplicationRef, MemoryShelf, Viewer};
pub use handler::local::LocalBackend;
pub(crate) use homes::{Homes, OwnerHome};
pub use keyed::{KeyedEngine, Watcher};
pub use llm_providers::{efforts, logo, maker};
pub(crate) use mcp_auth::McpAuth;
pub use providers::routing::{AiRouting, RoutingAccount, install as install_ai_routing};
pub use providers::{InMemoryProviderStore, ModelProviders};
pub use secrets::{InMemorySecretStore, SecretStore};

pub mod team {
    pub use agent_engine::team::{Me, Team};
}
pub use services::{BrowserAsk, BrowserMcp, ConnectedMcp, LocalServices};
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

pub use llm_providers::scripted::{Hold, Lender, borrow_from as borrow_processes_from, held_here as held_process};

pub fn lent_process(provider: &str, call: &str, arguments: &serde_json::Value) -> Result<serde_json::Value, String> {
    let known = llm_providers::providers::all().into_iter().any(|found| found.id() == provider);
    if !known {
        return Err(format!("no provider is called {provider}"));
    }
    llm_providers::scripted::lent(provider, call, arguments)
}

pub fn reload_providers() -> usize {
    llm_providers::providers::reload()
}
