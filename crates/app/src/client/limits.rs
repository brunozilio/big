use std::sync::Arc;

use domain::billing::AccountLimits;
use domain::data_policy::Requires;
use domain::model_roles::Tiers;
use domain::routing_rules::{AiRule, Routing, Who};

use crate::Client;
use crate::providers::routing::{RoutingAccount, Target};

impl Client {
    pub fn plan_limits(&self, language: domain::Language) -> Vec<AccountLimits> {
        self.services.providers.plan_limits(language)
    }

    pub fn ai_accounts(&self) -> Vec<RoutingAccount> {
        self.services.providers.routing_accounts()
    }

    pub fn ai_account_label(&self, reference: &str) -> String {
        self.services.providers.account_label(reference)
    }

    pub fn ai_route(&self, rules: &[AiRule], who: &Who, role: Option<&str>) -> Option<Routing> {
        let requires = Requires::default();
        let all = agent_engine::providers::all();
        let known: Vec<&str> = all.iter().map(|provider| provider.id()).collect();
        let target = |model: Option<&str>| Target {
            provider: model
                .and_then(|model| domain::routing::route(model, &known).provider)
                .map(domain::ModelProvider::named),
            requires: &requires,
            model: None,
        };
        self.services.providers.route(rules, who, role, &target, false)
    }

    pub fn model_tiers(&self) -> Arc<Tiers> {
        agent_engine::tiers::current()
    }
}
