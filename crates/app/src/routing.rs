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
    fn facts(&self, role: Option<&str>, provider: ModelProvider) -> Facts {
        let agent = self.request.session.agent.as_ref().map(|agent| agent.name.as_str());
        let run = Run {
            owner: self.owner.as_deref(),
            item: self.item.as_deref(),
            role,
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

    fn routed(&mut self, book: &RoutingBook, role: Option<&str>, wants: &Wants) -> Option<Routing> {
        let session = &self.request.session;
        let asked = wants.wanted.as_deref().unwrap_or(&session.model.id);
        let facts = self.facts(role, served_by(asked, session.model.provider));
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

    fn names_role(&self, rule: Option<&str>) -> bool {
        let Some(id) = rule else { return false };
        let fields = self.routing.role_fields();
        self.book.rules.iter().any(|rule| rule.id == id && fields.iter().any(|field| rule.conditions_on(field)))
    }

    fn role_book(&self) -> RoutingBook {
        let fields = self.routing.role_fields();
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
        let Some(routing) = self.routed(&book, role, &wants) else { return false };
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
        let book = self.role_book();
        let Some(routing) = self.routed(&book, Some(role), &wants) else { return };
        let own = self.names_role(routing.rule.as_deref());
        if !own && configured.is_none() {
            return;
        }
        let wants = if own { wants } else { Wants { tier: None, last: None, ..wants } };
        let pool = self.pool(&routing, &wants);
        let Some(model) = pool.first().map(|account| account.model.id.clone()).or(configured) else { return };
        if model == session.id {
            return;
        }
        self.request.session.roles.set(role, Some(model.clone()));
        let refused = pool.is_empty().then(|| refusal(self.providers, &routing, &self.request));
        let provider = pool.first().map_or_else(|| served_by(&model, session.provider), |first| first.model.provider);
        self.request.host.credentials.pinned.push(PinnedModel { model, provider, accounts: pool, refusal: refused });
    }

    fn other(&self, provider: ModelProvider) -> Option<OtherProvider> {
        let requires = &self.request.session.requires;
        let target = |_: Option<&str>| Target::only(requires, provider);
        let Some(routing) = self.providers.route(&self.book, &self.facts(None, provider), &target) else {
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
    for spec in tiers.roles() {
        asked.tier(&spec.name);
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
