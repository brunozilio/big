use std::sync::Arc;

use agent_engine::model::client::ProviderClient;
use agent_engine::model::http::NetHttp;
use domain::{Language, ModelProvider};
use llm_providers::locals::Local;

use super::ModelProviders;

pub(crate) fn local_models(language: Language) -> Vec<(ModelProvider, Local)> {
    let each = |known: &'static dyn llm_providers::Provider| {
        let provider = llm_providers::id(known);
        known.locals(language).into_iter().map(move |local| (provider, local))
    };
    agent_engine::providers::all().into_iter().flat_map(each).collect()
}

impl ModelProviders {
    pub fn resume_local(&self, provider: ModelProvider, key: &str) -> Result<(), String> {
        let known = agent_engine::providers::get(provider).map_err(|error| error.to_string())?;
        let credential = self.usable_key(provider)?;
        let client = ProviderClient::new(provider, Arc::new(NetHttp), Arc::new(credential));
        let config = client.current().map_err(|error| error.to_string())?;
        super::account::without_browser(|host| known.resume_local(key, &config, host)).map_err(|error| error.to_string())
    }

    pub fn remove_local(&self, provider: ModelProvider, key: &str) -> Result<(), String> {
        let known = agent_engine::providers::get(provider).map_err(|error| error.to_string())?;
        known.remove_local(key).map_err(|error| error.to_string())
    }
}
