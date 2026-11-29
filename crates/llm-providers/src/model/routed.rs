use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use platform::sync::Locked;

use domain::credentials::OtherProvider;
use domain::{ModelOption, ModelProvider};

use super::client::ProviderClient;
use super::http::Http;
use super::{BoxFuture, CancellationToken, ModelApi, ModelError, OnDelta, Reply, TurnRequest};

pub type Pinned = (String, Result<Arc<dyn ModelApi>, String>);

pub struct Routed {
    main: Arc<dyn ModelApi>,
    provider: ModelProvider,
    http: Arc<dyn Http>,
    others: Vec<OtherProvider>,
    built: Mutex<HashMap<(ModelProvider, String), Arc<dyn ModelApi>>>,
    pinned: Vec<Pinned>,
}

impl std::fmt::Debug for Routed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let others: Vec<ModelProvider> = self.others.iter().map(|other| other.provider).collect();
        f.debug_struct("Routed").field("provider", &self.provider).field("others", &others).finish_non_exhaustive()
    }
}

impl Routed {
    pub fn new(
        main: Arc<dyn ModelApi>,
        provider: ModelProvider,
        http: Arc<dyn Http>,
        others: Vec<OtherProvider>,
    ) -> Self {
        Self { main, provider, http, others, built: Mutex::default(), pinned: Vec::new() }
    }

    pub fn with_pinned(mut self, pinned: Vec<Pinned>) -> Self {
        self.pinned = pinned;
        self
    }

    fn other(&self, provider: ModelProvider, model: &str) -> Result<(Arc<dyn ModelApi>, Option<String>), ModelError> {
        let Some(other) = self.others.iter().find(|other| other.provider == provider) else {
            return Err(ModelError::Unauthorized(crate::providers::not_connected(provider, model)));
        };
        let mut built = self.built.locked();
        if let Some(api) = built.get(&(provider, model.to_owned())) {
            return Ok((Arc::clone(api), other.rule.clone()));
        }
        let option = ModelOption::new(model, model).served_by(provider);
        let api: Arc<dyn ModelApi> =
            Arc::new(ProviderClient::for_model(option, Arc::clone(&self.http), Arc::new(other.key.clone())));
        built.insert((provider, model.to_owned()), Arc::clone(&api));
        Ok((api, other.rule.clone()))
    }
}

impl ModelApi for Routed {
    fn turn<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(async move {
            if let Some((_, pinned)) = self.pinned.iter().find(|(model, _)| *model == request.model) {
                let api = pinned.as_ref().map_err(|refused| ModelError::Unauthorized(refused.clone()))?;
                return api.turn(request, on, cancel).await;
            }
            let known: Vec<&str> = crate::providers::all().iter().map(|provider| provider.id()).collect();
            let route = domain::routing::route(&request.model, &known);
            match route.provider.map(ModelProvider::named) {
                Some(provider) if provider != self.provider => {
                    let (api, rule) = self.other(provider, &request.model)?;
                    let reply = api.turn(request, on, cancel).await?;
                    let via = reply.via.map(|via| super::Via { rule: rule.clone(), ..via });
                    Ok(Reply { via, ..reply })
                }
                _ => self.main.turn(request, on, cancel).await,
            }
        })
    }
}
