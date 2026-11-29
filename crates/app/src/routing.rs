use domain::credentials::PinnedModel;
use domain::provider::ProviderKey;
use domain::routing_rules::{AiRule, Routing, Who};
use domain::{ModelOption, ModelProvider, PromptRequest};

use crate::providers::ModelProviders;
use crate::providers::routing::{Target, installed, served_by};

struct Asked<'a> {
    providers: &'a ModelProviders,
    rules: &'a [AiRule],
    who: Who,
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
    fn routed(&self, role: Option<&str>, configured: Option<&str>, advance: bool) -> Option<Routing> {
        let session = &self.request.session;
        let fallback = session.model.provider;
        let requires = &session.requires;
        let target = |model: Option<&str>| {
            let model = model.or(configured).unwrap_or(&session.model.id);
            Target { provider: Some(served_by(model, fallback)), requires, model: Some(model.to_owned()) }
        };
        self.providers.route(self.rules, &self.who, role, &target, advance)
    }

    fn rule_role(&self, routing: &Routing) -> Option<&str> {
        let id = routing.rule.as_deref()?;
        self.rules.iter().find(|rule| rule.id == id).and_then(|rule| rule.role.as_deref())
    }

    fn main(&mut self, role: Option<&str>) -> bool {
        let Some(routing) = self.routed(role, None, true) else { return false };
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
        let Some(routing) = self.routed(Some(role), configured.as_deref(), true) else { return };
        let own = self.rule_role(&routing).is_some().then(|| routing.model.clone()).flatten();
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
                match self.providers.route(self.rules, &self.who, None, &target, false) {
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
    let rules = routing.rules();
    if rules.is_empty() {
        return Applied::Nothing;
    }
    let who = routing.who(request.host.owner.as_deref(), request.host.attribution.item.as_deref());
    let mut asked = Asked { providers, rules: &rules, who, request: request.clone() };
    let tiers = agent_engine::tiers::current();
    let session_tier = tiers.all().iter().find(|spec| spec.session).map(|spec| spec.name.clone());
    let main = asked.main(session_tier.as_deref());
    for spec in tiers.roles() {
        asked.tier(&spec.name);
    }
    asked.request.host.credentials.other_models = asked.others();
    *request = asked.request;
    if main { Applied::All } else { Applied::Roles }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
