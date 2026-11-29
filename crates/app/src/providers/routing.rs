use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use domain::billing::{AccountLimits, PlanLimits};
use domain::data_policy::Requires;
use domain::provider::{ModelProvider, ProviderAccount, ProviderKey};
use domain::routing_rules::{self, Facts, Routing, RoutingBook, Run, Standing};
use platform::sync::Locked;

use super::ModelProviders;

pub trait AiRouting: Send + Sync {
    fn book(&self) -> RoutingBook;
    fn facts(&self, run: Run<'_>) -> Facts;
    fn role_fields(&self) -> Vec<String> {
        vec![domain::routing_rules::ROLE.to_owned()]
    }
}

static ROUTING: RwLock<Option<Arc<dyn AiRouting>>> = RwLock::new(None);

pub fn install(routing: Arc<dyn AiRouting>) {
    if let Ok(mut held) = ROUTING.write() {
        *held = Some(routing);
    }
}

pub(crate) fn installed() -> Option<Arc<dyn AiRouting>> {
    ROUTING.read().ok().and_then(|held| held.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoutingAccount {
    pub reference: String,
    pub provider: ModelProvider,
    pub label: String,
    pub service: bool,
    pub allowed: bool,
    pub lapsed: bool,
    pub used: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Target<'a> {
    pub provider: Option<ModelProvider>,
    pub requires: &'a Requires,
    pub model: Option<String>,
}

fn key_of(account: &ProviderAccount) -> &str {
    if account.id.is_empty() { &account.label } else { &account.id }
}

pub(crate) fn served_by(model: &str, fallback: ModelProvider) -> ModelProvider {
    let all = agent_engine::providers::all();
    let known: Vec<&str> = all.iter().map(|provider| provider.id()).collect();
    domain::routing::route(model, &known).provider.map_or(fallback, ModelProvider::named)
}

fn most_used(limits: &PlanLimits) -> Option<f64> {
    let PlanLimits::Known(usage) = limits else { return None };
    usage.windows.iter().map(|window| window.used_percent).reduce(f64::max)
}

impl ModelProviders {
    pub fn routing_accounts(&self) -> Vec<RoutingAccount> {
        let book = self.store.load();
        agent_engine::providers::all()
            .into_iter()
            .map(|known| ModelProvider::named(known.id()))
            .flat_map(|provider| {
                book.accounts(provider)
                    .iter()
                    .map(|account| {
                        let way = self.way_of(provider, account);
                        RoutingAccount {
                            reference: routing_rules::account_ref(provider.id(), key_of(account)),
                            provider,
                            label: account.label.clone(),
                            service: super::gate::holder(provider, &way) == llm_providers::ways::SERVICE,
                            allowed: super::gate::allows(provider, &way),
                            lapsed: account.lapsed,
                            used: self.used.locked().get(&(provider, account.label.clone())).copied(),
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub(crate) fn remember_limits(&self, limits: &[AccountLimits]) {
        let mut used = self.used.locked();
        for account in limits {
            let key = (account.provider, account.account.clone());
            match most_used(&account.limits) {
                Some(percent) => used.insert(key, percent),
                None => used.remove(&key),
            };
        }
    }

    pub fn standing(&self, reference: &str, target: Target<'_>) -> Standing {
        let Some((provider, wanted)) = routing_rules::split_ref(reference) else {
            return Standing { missing: true, ..Standing::default() };
        };
        let provider = ModelProvider::named(provider);
        let book = self.store.load();
        let Some(account) = book.accounts(provider).iter().find(|account| key_of(account) == wanted) else {
            return Standing { missing: true, ..Standing::default() };
        };
        let way = self.way_of(provider, account);
        let unmet = target
            .model
            .as_deref()
            .is_some_and(|model| agent_engine::data_gate::unmet(target.requires, model, provider).is_some());
        Standing {
            missing: false,
            elsewhere: target.provider.is_some_and(|wanted| wanted != provider),
            blocked: !super::gate::allows(provider, &way),
            unmet,
            lapsed: account.lapsed,
            used: self.used.locked().get(&(provider, account.label.clone())).copied(),
        }
    }

    pub fn route<'r>(
        &self,
        book: &RoutingBook,
        facts: &Facts,
        target: &dyn Fn(Option<&str>) -> Target<'r>,
    ) -> Option<Routing> {
        let turns = self.rotations.locked().clone();
        let turn = |rule: &str| turns.get(rule).copied().unwrap_or_default();
        let check = |model: Option<&str>, reference: &str| self.standing(reference, target(model));
        routing_rules::resolve(book, facts, &check, &turn)
    }

    pub(crate) fn advance(&self, rules: &[String]) {
        let mut turns = self.rotations.locked();
        for rule in rules {
            *turns.entry(rule.clone()).or_default() += 1;
        }
    }

    pub fn routed_key(&self, reference: &str) -> Option<(String, ProviderKey)> {
        let (provider, wanted) = routing_rules::split_ref(reference)?;
        let provider = ModelProvider::named(provider);
        let book = self.store.load();
        let account = book.accounts(provider).iter().find(|account| key_of(account) == wanted)?;
        let key = self.account_key(provider, &account.id).ok()?;
        Some((account.label.clone(), key))
    }

    pub fn account_label(&self, reference: &str) -> String {
        let Some((provider, wanted)) = routing_rules::split_ref(reference) else { return reference.to_owned() };
        let provider = ModelProvider::named(provider);
        let book = self.store.load();
        let found = book.accounts(provider).iter().find(|account| key_of(account) == wanted);
        let name = agent_engine::providers::name(provider);
        found.map_or_else(|| reference.to_owned(), |account| format!("{name} · {}", account.label))
    }
}

pub(crate) type Used = Arc<std::sync::Mutex<HashMap<(ModelProvider, String), f64>>>;
pub(crate) type Turns = Arc<std::sync::Mutex<HashMap<String, u64>>>;

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
