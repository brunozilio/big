use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use domain::ModelOption;
use domain::billing::{AccountLimits, PlanLimits};
use domain::data_policy::Requires;
use domain::provider::{ModelProvider, ProviderAccount, ProviderKey};
use domain::routing_rules::{self, Facts, Routing, RoutingBook, Run, Standing, Window};
use platform::sync::Locked;

use super::ModelProviders;

pub trait AiRouting: Send + Sync {
    fn book(&self) -> RoutingBook;
    fn facts(&self, run: Run<'_>) -> Facts;
    fn role_fields(&self) -> Vec<String> {
        Vec::new()
    }
    fn purpose_fields(&self) -> Vec<String> {
        Vec::new()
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
    pub id: String,
    pub former: String,
    pub provider: ModelProvider,
    pub label: String,
    pub way: String,
    pub service: bool,
    pub allowed: bool,
    pub lapsed: bool,
    pub windows: Vec<Window>,
}

#[derive(Debug, Clone)]
pub struct Target<'a> {
    pub requires: &'a Requires,
    pub only: Option<ModelProvider>,
    pub home: ModelProvider,
    pub model: Option<String>,
    pub wanted: Option<String>,
    pub tier: Option<String>,
    pub last: Option<String>,
}

impl<'a> Target<'a> {
    pub fn anywhere(requires: &'a Requires, home: ModelProvider) -> Self {
        Self { requires, only: None, home, model: None, wanted: None, tier: None, last: None }
    }

    pub fn only(requires: &'a Requires, provider: ModelProvider) -> Self {
        Self { only: Some(provider), ..Self::anywhere(requires, provider) }
    }
}

fn fits(model: &str, provider: ModelProvider, home: ModelProvider) -> bool {
    let all = agent_engine::providers::all();
    let known: Vec<&str> = all.iter().map(|provider| provider.id()).collect();
    match domain::routing::route(model, &known).provider {
        Some(prefix) => prefix == provider.id(),
        None => provider == home || agent_engine::providers::find(provider).is_some_and(|found| found.serves(model)),
    }
}

pub(crate) type Models = Arc<std::sync::Mutex<HashMap<ModelProvider, Vec<ModelOption>>>>;

fn former_ref(provider: ModelProvider, account: &ProviderAccount) -> String {
    let key = if account.id.is_empty() { &account.label } else { &account.id };
    format!("{}:{key}", provider.id())
}

pub(crate) fn served_by(model: &str, fallback: ModelProvider) -> ModelProvider {
    let all = agent_engine::providers::all();
    let known: Vec<&str> = all.iter().map(|provider| provider.id()).collect();
    domain::routing::route(model, &known).provider.map_or(fallback, ModelProvider::named)
}

fn windows_of(limits: &PlanLimits) -> Option<Vec<Window>> {
    let PlanLimits::Known(usage) = limits else { return None };
    let windows: Vec<Window> =
        usage.windows.iter().map(|window| Window::new(&window.id, &window.label, window.used_percent)).collect();
    (!windows.is_empty()).then_some(windows)
}

impl ModelProviders {
    fn stamped(&self) -> domain::provider::ProviderBook {
        let book = self.store.load();
        if !book.unstamped() {
            return book;
        }
        let _guard = self.lock.locked();
        let stamped = self.store.update(&mut |book| {
            book.stamp(&mut || uuid::Uuid::new_v4().to_string());
        });
        if let Err(error) = stamped {
            tracing::warn!(%error, "the AI accounts could not be given their stable ids");
        }
        self.store.load()
    }

    fn windows(&self, provider: ModelProvider, account: &ProviderAccount) -> Vec<Window> {
        self.used.locked().get(&(provider, account.label.clone())).cloned().unwrap_or_default()
    }

    pub fn routing_accounts(&self) -> Vec<RoutingAccount> {
        let book = self.stamped();
        agent_engine::providers::all()
            .into_iter()
            .map(|known| ModelProvider::named(known.id()))
            .flat_map(|provider| {
                book.accounts(provider)
                    .iter()
                    .map(|account| {
                        let way = self.way_of(provider, account);
                        RoutingAccount {
                            id: account.handle.clone(),
                            former: former_ref(provider, account),
                            provider,
                            label: account.label.clone(),
                            service: super::gate::holder(provider, &way) == llm_providers::ways::SERVICE,
                            allowed: super::gate::allows(provider, &way),
                            way,
                            lapsed: account.lapsed,
                            windows: self.windows(provider, account),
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
            match windows_of(&account.limits) {
                Some(windows) => used.insert(key, windows),
                None => used.remove(&key),
            };
        }
    }

    pub fn standing(&self, id: &str, target: Target<'_>) -> Standing {
        let book = self.store.load();
        let Some((provider, account)) = book.by_handle(id) else {
            return Standing { missing: true, ..Standing::default() };
        };
        let way = self.way_of(provider, account);
        let serving = self.served(provider, &way, &target, Some(account));
        let unmet = serving
            .as_deref()
            .filter(|model| !model.is_empty())
            .is_some_and(|model| agent_engine::data_gate::unmet(target.requires, model, provider).is_some());
        Standing {
            missing: false,
            elsewhere: serving.is_none(),
            blocked: !super::gate::allows(provider, &way),
            unmet,
            lapsed: account.lapsed,
            windows: self.windows(provider, account),
        }
    }

    pub fn serving(&self, provider: ModelProvider, way: &str, target: &Target<'_>) -> Option<String> {
        self.served(provider, way, target, None)
    }

    pub(crate) fn serving_account(&self, id: &str, target: &Target<'_>) -> Option<String> {
        let book = self.store.load();
        let (provider, account) = book.by_handle(id)?;
        let way = self.way_of(provider, account);
        self.served(provider, &way, target, Some(account))
    }

    fn served(
        &self,
        provider: ModelProvider,
        way: &str,
        target: &Target<'_>,
        account: Option<&ProviderAccount>,
    ) -> Option<String> {
        if let Some(only) = target.only {
            return (only == provider).then(String::new);
        }
        if target.model.is_none() && target.wanted.is_none() && target.tier.is_none() && target.last.is_none() {
            return Some(String::new());
        }
        let fit = |model: &str| fits(model, provider, target.home) && self.lists(model, provider, target.home, account);
        if let Some(model) = target.model.as_deref() {
            return fit(model).then(|| model.to_owned());
        }
        if let Some(wanted) = target.wanted.as_deref().filter(|wanted| fit(wanted)) {
            return Some(wanted.to_owned());
        }
        let found = agent_engine::providers::find(provider);
        let declared = target.tier.as_deref().and_then(|tier| {
            let tiers = agent_engine::tiers::current();
            llm_providers::ways::declared_tier(found?, way, &tiers, tier)
        });
        let catalog = || {
            let tier = target.tier.as_deref()?;
            let asks = found.is_some_and(|found| llm_providers::ways::catalog_tiers(found, way));
            asks.then(|| self.catalog_tier(provider, way, account?, tier)).flatten()
        };
        if let Some(declared) = declared.or_else(catalog) {
            let own = provider == target.home || declared.starts_with(&format!("{}:", provider.id()));
            return Some(if own { declared.to_owned() } else { format!("{}:{declared}", provider.id()) });
        }
        target.last.as_deref().filter(|last| fit(last)).map(str::to_owned)
    }

    pub fn described(&self, provider: ModelProvider, model: &str, key: &ProviderKey) -> ModelOption {
        let known = self.models.locked().get(&provider).cloned();
        let listed = known.unwrap_or_else(|| match self.catalog.models(provider, key.clone()) {
            Ok(listed) => {
                self.models.locked().insert(provider, listed.clone());
                listed
            }
            Err(error) => {
                tracing::warn!(%error, model, "the provider's catalog could not be read to describe a routed model");
                Vec::new()
            }
        });
        let bare = model.split_once(':').filter(|(prefix, _)| *prefix == provider.id()).map_or(model, |(_, rest)| rest);
        match listed.iter().find(|known| known.is_named(model) || known.is_named(bare)) {
            Some(found) => ModelOption { id: model.to_owned(), ..found.clone() }.served_by(provider),
            None => ModelOption::new(model, model).served_by(provider),
        }
    }

    pub(crate) fn remember_models(&self, provider: ModelProvider, listed: &[ModelOption]) {
        self.models.locked().insert(provider, listed.to_vec());
        self.forget_catalogs(provider);
    }

    pub fn route<'r>(
        &self,
        book: &RoutingBook,
        facts: &Facts,
        target: &dyn Fn(Option<&str>) -> Target<'r>,
    ) -> Option<Routing> {
        let turns = self.rotations.locked().clone();
        let turn = |rule: &str| turns.get(rule).copied().unwrap_or_default();
        let check = |model: Option<&str>, id: &str| self.standing(id, target(model));
        routing_rules::resolve(book, facts, &check, &turn)
    }

    pub(crate) fn advance(&self, rules: &[String]) {
        let mut turns = self.rotations.locked();
        for rule in rules {
            *turns.entry(rule.clone()).or_default() += 1;
        }
    }

    pub fn routed_account(&self, id: &str) -> Option<(ModelProvider, String, ProviderKey)> {
        let book = self.store.load();
        let (provider, account) = book.by_handle(id)?;
        let key = self.account_key(provider, &account.id).ok()?;
        Some((provider, account.label.clone(), key))
    }

    pub fn routed_key(&self, id: &str) -> Option<(String, ProviderKey)> {
        let book = self.store.load();
        let (provider, account) = book.by_handle(id)?;
        let key = self.account_key(provider, &account.id).ok()?;
        Some((account.label.clone(), key))
    }

    pub fn account_label(&self, id: &str) -> String {
        let book = self.store.load();
        let found = book.by_handle(id);
        found.map_or_else(
            || id.to_owned(),
            |(provider, account)| {
                let shown = super::gate::account_shown(provider, &account.label);
                format!("{} · {shown}", agent_engine::providers::name(provider))
            },
        )
    }
}

pub(crate) type Used = Arc<std::sync::Mutex<HashMap<(ModelProvider, String), Vec<Window>>>>;
pub(crate) type Turns = Arc<std::sync::Mutex<HashMap<String, u64>>>;

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
