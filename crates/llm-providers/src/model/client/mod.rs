mod answers;
mod batch;
pub mod oauth;
mod transport;
mod turns;

use super::http::Http;
use super::{BoxFuture, CancellationToken, KeySource, ModelApi, ModelError, OnDelta, Reply, TurnRequest};
use domain::{ModelOption, ModelProvider};
use std::sync::Arc;
use tokio::sync::Mutex;

pub use llm_providers::Config;
pub use llm_providers::oauth::Tokens;
use transport::Transport;

#[cfg(not(test))]
const BACKOFF: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(test)]
const BACKOFF: std::time::Duration = std::time::Duration::ZERO;

struct Ready {
    transport: Arc<Transport>,
    api: Arc<dyn ModelApi>,
}

pub struct ProviderClient {
    ready: Result<Ready, ModelError>,
}

impl std::fmt::Debug for ProviderClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let provider = self.ready.as_ref().map(|ready| ready.transport.provider.id());
        f.debug_struct("ProviderClient").field("provider", &provider).finish_non_exhaustive()
    }
}

impl ProviderClient {
    pub fn new(provider: ModelProvider, http: Arc<dyn Http>, keys: Arc<dyn KeySource>) -> Self {
        Self { ready: Self::configured(provider, http, keys, None) }
    }

    pub fn for_model(model: ModelOption, http: Arc<dyn Http>, keys: Arc<dyn KeySource>) -> Self {
        Self { ready: Self::configured(model.provider, http, keys, Some(model)) }
    }

    fn configured(
        provider: ModelProvider,
        http: Arc<dyn Http>,
        keys: Arc<dyn KeySource>,
        model: Option<ModelOption>,
    ) -> Result<Ready, ModelError> {
        let provider = crate::providers::get(provider)?;
        let windows = std::sync::Mutex::new(llm_providers::batch::Windows::configured());
        let transport = Arc::new(Transport {
            provider,
            http,
            keys,
            turns: Default::default(),
            cached: Mutex::new(None),
            model,
            windows,
        });
        let api: Arc<dyn ModelApi> = Arc::new(answers::Answers::new(Arc::clone(&transport), BACKOFF));
        Ok(Ready { transport, api })
    }

    pub fn batching(self, windows: llm_providers::batch::Windows) -> Self {
        if let Ok(ready) = self.ready.as_ref() {
            *ready.transport.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = windows;
        }
        self
    }

    fn ready(&self) -> Result<&Ready, ModelError> {
        self.ready.as_ref().map_err(Clone::clone)
    }

    pub fn models(&self) -> Result<Vec<ModelOption>, ModelError> {
        self.ready()?.transport.models()
    }

    pub fn current(&self) -> Result<Config, ModelError> {
        self.ready()?.transport.config(false)
    }

    pub fn limits(&self, language: domain::Language) -> Result<Option<domain::billing::PlanUsage>, ModelError> {
        self.ready()?.transport.limits(language)
    }

    pub async fn search(
        &self,
        query: &str,
        cancel: &CancellationToken,
    ) -> Option<Result<Vec<llm_providers::web_search::Hit>, ModelError>> {
        self.ready().ok()?.transport.search(query, cancel).await
    }
}

impl ModelApi for ProviderClient {
    fn turn<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let ready = self.ready()?;
            let config = {
                let Some(_turn) = ready.transport.turns.take_unless(cancel).await else {
                    return Err(ModelError::Cancelled);
                };
                ready.transport.config_under(false, cancel).await?
            };
            let mut reply = batch::marking(ready.api.turn(request, on, cancel)).await?;
            let provider = ready.transport.provider;
            reply.basis = Some(llm_providers::ways::basis(provider, &config));
            let way = llm_providers::ways::method_of(provider, &config);
            reply.via = Some(super::Via { provider: provider.id().to_owned(), model: request.model.clone(), rule: None, way });
            Ok(reply)
        })
    }
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod refresh_tests;

#[cfg(test)]
#[path = "answers_tests.rs"]
mod answers_tests;
