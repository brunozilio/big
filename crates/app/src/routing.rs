use domain::model_roles::{Feature, ModelRoles, Tiers, role_key};
use domain::credentials::{OtherProvider, PinnedModel, PoolAccount};
use std::sync::Arc;

use domain::routing_rules::{Facts, Pick, Routing, RoutingBook, Run};
use domain::{ModelOption, ModelProvider, PromptRequest};

use crate::providers::ModelProviders;
use crate::providers::routing::{AiRouting, Target, installed, served_by};

struct Asked<'a> {
    providers: &'a ModelProviders,
    routing: Arc<dyn AiRouting>,
    book: RoutingBook,
    owner: Option<String>,
    item: Option<String>,
    rotated: Vec<String>,
    request: PromptRequest,
}

#[derive(Clone, Copy, Default)]
struct Asks<'a> {
    role: Option<&'a str>,
    purpose: Option<Feature>,
}

#[derive(Clone)]
struct Wants {
    tier: Option<String>,
    wanted: Option<String>,
    last: Option<String>,
}

fn refusal(providers: &ModelProviders, routing: &Routing, request: &PromptRequest) -> String {
    let language = request.session.language.unwrap_or_default();
    domain::routing_rules::refusal(routing, language, &|reference| providers.account_label(reference))
}

impl Asked<'_> {
    fn facts(&self, asks: Asks<'_>, provider: ModelProvider) -> Facts {
        let agent = self.request.session.agent.as_ref().map(|agent| agent.name.as_str());
        let run = Run {
            owner: self.owner.as_deref(),
            item: self.item.as_deref(),
            role: asks.role,
            purpose: asks.purpose.map(Feature::name),
            provider: Some(provider.id()),
            agent,
        };
        self.routing.facts(run)
    }

    fn target(&self, model: Option<&str>, wants: &Wants) -> Target<'_> {
        let session = &self.request.session;
        Target {
            requires: &session.requires,
            only: None,
            home: session.model.provider,
            model: model.map(str::to_owned),
            wanted: wants.wanted.clone(),
            tier: wants.tier.clone(),
            last: wants.last.clone(),
        }
    }

    fn routed(&mut self, book: &RoutingBook, asks: Asks<'_>, wants: &Wants) -> Option<Routing> {
        let session = &self.request.session;
        let asked = wants.wanted.as_deref().unwrap_or(&session.model.id);
        let facts = self.facts(asks, served_by(asked, session.model.provider));
        let target = |model: Option<&str>| self.target(model, wants);
        let routing = self.providers.route(book, &facts, &target)?;
        for rule in &routing.rotated {
            if !self.rotated.contains(rule) {
                self.rotated.push(rule.clone());
            }
        }
        Some(routing)
    }

    fn account(&self, pick: &Pick, wants: &Wants) -> Option<PoolAccount> {
        let (provider, label, key) = self.providers.routed_account(&pick.account)?;
        let model = self.providers.serving_account(&pick.account, &self.target(pick.model.as_deref(), wants))?;
        let session = &self.request.session.model;
        let model = if model == session.id && provider == session.provider {
            session.clone()
        } else {
            self.providers.described(provider, &model, &key)
        };
        Some(PoolAccount { label, key, model, rule: Some(pick.rule.clone()) })
    }

    fn pool(&self, routing: &Routing, wants: &Wants) -> Vec<PoolAccount> {
        routing.picks.iter().filter_map(|pick| self.account(pick, wants)).collect()
    }

    fn names(&self, rule: Option<&str>, fields: &[String]) -> bool {
        let Some(id) = rule else { return false };
        self.book.rules.iter().any(|rule| rule.id == id && fields.iter().any(|field| rule.conditions_on(field)))
    }

    fn book_for(&self, fields: &[String]) -> RoutingBook {
        let mut book = self.book.clone();
        for rule in &mut book.rules {
            if !fields.iter().any(|field| rule.conditions_on(field)) {
                rule.model = None;
            }
        }
        book
    }

    fn main(&mut self, role: Option<&str>) -> bool {
        let session = self.request.session.model.id.clone();
        let wants = Wants { tier: role.map(str::to_owned), wanted: Some(session), last: None };
        let book = self.book.clone();
        let Some(routing) = self.routed(&book, Asks { role, purpose: None }, &wants) else { return false };
        let pool = self.pool(&routing, &wants);
        let refused = pool.is_empty().then(|| refusal(self.providers, &routing, &self.request));
        if let Some(first) = pool.first() {
            self.request.session.model = first.model.clone();
        }
        let credentials = &mut self.request.host.credentials;
        credentials.model = pool.first().map(|account| account.key.clone());
        credentials.model_pool = pool;
        credentials.model_refusal = refused;
        credentials.model_rule = routing.rule;
        true
    }

    fn tier(&mut self, role: &str) {
        let configured = self.request.session.roles.get(role).map(str::to_owned);
        let session = self.request.session.model.clone();
        let wants = Wants { tier: Some(role.to_owned()), wanted: configured.clone(), last: Some(session.id.clone()) };
        let fields = self.routing.role_fields();
        let book = self.book_for(&fields);
        let Some(routing) = self.routed(&book, Asks { role: Some(role), purpose: None }, &wants) else { return };
        let own = self.names(routing.rule.as_deref(), &fields);
        if !own && configured.is_none() {
            return;
        }
        let wants = if own { wants } else { Wants { tier: None, last: None, ..wants } };
        let pool = self.pool(&routing, &wants);
        let Some(model) = pool.first().map(|account| account.model.id.clone()).or(configured) else { return };
        if model != session.id {
            self.pin(role, model, &routing, pool);
        }
    }

    fn purpose(&mut self, feature: Feature, tiers: &Tiers, roles: &ModelRoles) {
        let fields = self.routing.purpose_fields();
        if !self.book.rules.iter().any(|rule| fields.iter().any(|field| rule.conditions_on(field))) {
            return;
        }
        let tier = tiers.for_feature(feature).map(|spec| spec.name.clone());
        let configured = roles.feature(feature).or_else(|| roles.get(tier.as_deref()?)).map(str::to_owned);
        let session = self.request.session.model.id.clone();
        let wants = Wants { tier: tier.clone(), wanted: configured, last: Some(session.clone()) };
        let both: Vec<String> = self.routing.role_fields().into_iter().chain(fields.iter().cloned()).collect();
        let book = self.book_for(&both);
        let asks = Asks { role: tier.as_deref(), purpose: Some(feature) };
        let Some(routing) = self.routed(&book, asks, &wants) else { return };
        if !self.names(routing.rule.as_deref(), &fields) {
            return;
        }
        let mut pool = self.pool(&routing, &wants);
        if !feature.in_background() {
            pool.retain(|account| self.names(account.rule.as_deref(), &fields));
        }
        let Some(model) = pool.first().map(|account| account.model.id.clone()) else { return };
        let key = role_key(feature.name());
        if !feature.in_background() && self.held_by_another(&model, &pool) {
            tracing::warn!(model, purpose = feature.name(), "another rule already holds this model on other accounts; the purpose keeps the session's model");
            self.request.session.roles.set(&key, None);
            return;
        }
        if model == session {
            self.request.session.roles.set(&key, Some(model));
            return;
        }
        self.pin(&key, model, &routing, pool);
    }

    fn held_by_another(&self, model: &str, pool: &[PoolAccount]) -> bool {
        let labels = |accounts: &[PoolAccount]| accounts.iter().map(|account| account.label.clone()).collect::<Vec<_>>();
        let held = self.request.host.credentials.pinned.iter().find(|pinned| pinned.model == model);
        held.is_some_and(|pinned| labels(&pinned.accounts) != labels(pool))
    }

    fn pin(&mut self, role: &str, model: String, routing: &Routing, pool: Vec<PoolAccount>) {
        let session = self.request.session.model.provider;
        self.request.session.roles.set(role, Some(model.clone()));
        let refused = pool.is_empty().then(|| refusal(self.providers, routing, &self.request));
        let provider = pool.first().map_or_else(|| served_by(&model, session), |first| first.model.provider);
        self.request.host.credentials.pinned.push(PinnedModel { model, provider, accounts: pool, refusal: refused });
    }

    fn other(&self, provider: ModelProvider) -> Option<OtherProvider> {
        let requires = &self.request.session.requires;
        let target = |_: Option<&str>| Target::only(requires, provider);
        let Some(routing) = self.providers.route(&self.book, &self.facts(Asks::default(), provider), &target) else {
            return self.providers.usable_key(provider).ok().map(|key| OtherProvider::new(provider, key));
        };
        routing.picks.iter().find_map(|pick| {
            let (_, _, key) = self.providers.routed_account(&pick.account)?;
            Some(OtherProvider { provider, key, rule: Some(pick.rule.clone()) })
        })
    }

    fn others(&self) -> Vec<OtherProvider> {
        let session = self.request.session.model.provider;
        agent_engine::providers::all()
            .into_iter()
            .map(|provider| ModelProvider::named(provider.id()))
            .filter(|provider| *provider != session)
            .filter_map(|provider| self.other(provider))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    Nothing,
    Roles,
    All,
}

pub(crate) fn apply(providers: &ModelProviders, request: &mut PromptRequest) -> Applied {
    let Some(routing) = installed() else { return Applied::Nothing };
    let book = routing.book();
    if book.rules.is_empty() {
        return Applied::Nothing;
    }
    let owner = request.host.owner.clone();
    let item = request.host.attribution.item.clone();
    let mut asked = Asked { providers, routing, book, owner, item, rotated: Vec::new(), request: request.clone() };
    let tiers = agent_engine::tiers::current();
    asked.request.session.roles = request.session.roles.settled(&tiers);
    let session_tier = tiers.all().iter().find(|spec| spec.session).map(|spec| spec.name.clone());
    let main = asked.main(session_tier.as_deref());
    let before = asked.request.session.roles.clone();
    for spec in tiers.roles() {
        asked.tier(&spec.name);
    }
    for spec in &domain::model_roles::FEATURES {
        asked.purpose(spec.feature, &tiers, &before);
    }
    asked.request.host.credentials.other_models = asked.others();
    providers.advance(&asked.rotated);
    *request = asked.request;
    if main { Applied::All } else { Applied::Roles }
}

pub(crate) fn unrouted(model: &ModelOption, keys: Vec<(String, domain::provider::ProviderKey)>) -> Vec<PoolAccount> {
    keys.into_iter().map(|(label, key)| PoolAccount::new(&label, key, model)).collect()
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
