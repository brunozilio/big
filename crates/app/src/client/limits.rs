use std::sync::Arc;

use domain::billing::AccountLimits;
use domain::data_policy::Requires;
use domain::model_roles::Tiers;
use domain::routing_rules::{Facts, Routing, RoutingBook};

use crate::Client;
use crate::providers::routing::{RoutingAccount, Target};

impl Client {
    pub fn plan_limits(&self, language: domain::Language) -> Vec<AccountLimits> {
        self.services.providers.plan_limits(language)
    }

    pub fn local_models(&self, language: domain::Language) -> Vec<(domain::ModelProvider, llm_providers::locals::Local)> {
        crate::providers::local_models(language)
    }

    pub fn warm(&self, model: &domain::ModelOption) -> Result<bool, String> {
        self.services.providers.warm(model)
    }

    pub fn resume_local(&self, provider: domain::ModelProvider, key: &str) -> Result<(), String> {
        self.services.providers.resume_local(provider, key)
    }

    pub fn remove_local(&self, provider: domain::ModelProvider, key: &str) -> Result<(), String> {
        self.services.providers.remove_local(provider, key)
    }

    pub fn ai_accounts(&self) -> Vec<RoutingAccount> {
        self.services.providers.routing_accounts()
    }

    pub fn ai_account_label(&self, reference: &str) -> String {
        self.services.providers.account_label(reference)
    }

    pub fn ai_route(&self, book: &RoutingBook, facts: &Facts) -> Option<Routing> {
        let requires = Requires::default();
        let all = agent_engine::providers::all();
        let known: Vec<&str> = all.iter().map(|provider| provider.id()).collect();
        let target = |model: Option<&str>| {
            let prefix = model.and_then(|model| domain::routing::route(model, &known).provider);
            match prefix.map(domain::ModelProvider::named) {
                Some(provider) => Target::only(&requires, provider),
                None => Target::anywhere(&requires, domain::ModelProvider::default()),
            }
        };
        self.services.providers.route(book, facts, &target)
    }

    pub fn model_tiers(&self) -> Arc<Tiers> {
        agent_engine::tiers::current()
    }
}
