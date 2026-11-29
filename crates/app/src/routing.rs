use domain::credentials::PinnedModel;
use domain::provider::ProviderKey;
use std::sync::Arc;

use domain::routing_rules::{Facts, Routing, RoutingBook, Run};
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

fn keys(providers: &ModelProviders, routing: &Routing) -> Vec<(String, ProviderKey)> {
    routing.accounts.iter().filter_map(|reference| providers.routed_key(reference)).collect()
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

    fn routed(&mut self, role: Option<&str>, configured: Option<&str>) -> Option<Routing> {
        let session = &self.request.session;
        let fallback = session.model.provider;
        let facts = self.facts(role, served_by(configured.unwrap_or(&session.model.id), fallback));
        let requires = &session.requires;
        let target = |model: Option<&str>| {
            let model = model.or(configured).unwrap_or(&session.model.id);
            Target { provider: Some(served_by(model, fallback)), requires, model: Some(model.to_owned()) }
        };
        let routing = self.providers.route(&self.book, &facts, &target)?;
        for rule in &routing.rotated {
            if !self.rotated.contains(rule) {
                self.rotated.push(rule.clone());
            }
        }
        Some(routing)
    }

    fn names_role(&self, routing: &Routing) -> bool {
        let Some(id) = routing.rule.as_deref() else { return false };
        let fields = self.routing.role_fields();
        self.book.rules.iter().any(|rule| rule.id == id && fields.iter().any(|field| rule.conditions_on(field)))
    }

    fn main(&mut self, role: Option<&str>) -> bool {
        let Some(routing) = self.routed(role, None) else { return false };
        let session = &mut self.request.session;
        if let Some(model) = routing.model.as_ref().filter(|model| **model != session.model.id) {
            let provider = served_by(model, session.model.provider);
            session.model = ModelOption::new(model, model).served_by(provider);
        }
        let (accounts, mut keys): (Vec<String>, Vec<ProviderKey>) = keys(self.providers, &routing).into_iter().unzip();
        let refused = keys.is_empty().then(|| refusal(self.providers, &routing, &self.request));
        let credentials = &mut self.request.host.credentials;
        credentials.model = (!keys.is_empty()).then(|| keys.remove(0));
        credentials.model_pool = keys;
        credentials.model_accounts = accounts;
        credentials.model_refusal = refused;
        credentials.model_rule = routing.rule;
        true
    }

    fn tier(&mut self, role: &str) {
        let configured = self.request.session.roles.get(role).map(str::to_owned);
        let Some(routing) = self.routed(Some(role), configured.as_deref()) else { return };
        let own = self.names_role(&routing).then(|| routing.model.clone()).flatten();
        let Some(model) = own.clone().or(configured) else { return };
        if model == self.request.session.model.id {
            return;
        }
        if own.is_some() {
            self.request.session.roles.set(role, Some(model.clone()));
        }
        let accounts = keys(self.providers, &routing);
        let refused = accounts.is_empty().then(|| refusal(self.providers, &routing, &self.request));
        let provider = served_by(&model, self.request.session.model.provider);
        self.request.host.credentials.pinned.push(PinnedModel { model, provider, accounts, refusal: refused });
    }

    fn others(&self) -> Vec<(ModelProvider, ProviderKey)> {
        let session = self.request.session.model.provider;
        agent_engine::providers::all()
            .into_iter()
            .map(|provider| ModelProvider::named(provider.id()))
            .filter(|provider| *provider != session)
            .filter_map(|provider| {
                let requires = &self.request.session.requires;
                let target = |_: Option<&str>| Target { provider: Some(provider), requires, model: None };
                match self.providers.route(&self.book, &self.facts(None, provider), &target) {
                    Some(routing) => keys(self.providers, &routing).into_iter().next().map(|(_, key)| (provider, key)),
                    None => self.providers.usable_key(provider).ok().map(|key| (provider, key)),
                }
            })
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
    let mut asked =
        Asked { providers, routing, book, owner, item, rotated: Vec::new(), request: request.clone() };
    let tiers = agent_engine::tiers::current();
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

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
