use domain::billing::Basis;
use serde::Deserialize;
use domain::model_roles::{BACKGROUND, Tiers};
use serde_json::Value;

use crate::{Config, Provider};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WayBilling {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub prices: crate::prices::Prices,
    #[serde(default)]
    pub price_date: String,
}

pub fn read_billing(way: &Value) -> Option<WayBilling> {
    let usage = way.get("usage").filter(|usage| usage.is_object())?;
    serde_json::from_value(usage.clone())
        .map_err(|error| tracing::warn!(%error, "a way's usage declaration is not valid"))
        .ok()
}

pub fn billing<'a>(provider: &'a dyn Provider, method: &str) -> Option<&'a WayBilling> {
    let method = method.trim();
    if method.is_empty() { None } else { provider.way_billing(method) }
}

pub fn tier_model(provider: &dyn Provider, method: &str, tier: &str) -> Option<String> {
    let tier = tier.trim().to_ascii_lowercase();
    let own = declared(provider, method.trim()).and_then(|way| {
        let models = way.get("tierModels")?.as_object()?.clone();
        let named = models.into_iter().find(|(name, _)| name.trim().eq_ignore_ascii_case(&tier))?.1;
        named.as_str().map(str::trim).filter(|model| !model.is_empty()).map(str::to_owned)
    });
    own.or_else(|| provider.tier_model(&tier).map(str::to_owned))
}

pub fn declared_tier(provider: &dyn Provider, method: &str, tiers: &Tiers, tier: &str) -> Option<String> {
    let listed = tiers.known(tier);
    let names: Vec<&str> = listed.map_or_else(|| vec![tier], |spec| spec.names().collect());
    let own = names.into_iter().find_map(|name| tier_model(provider, method, name));
    own.or_else(|| tiers.is_background(tier).then(|| tier_model(provider, method, BACKGROUND)).flatten())
}

pub fn catalog_tiers(provider: &dyn Provider, method: &str) -> bool {
    let own = declared(provider, method.trim()).and_then(|way| way.get("catalogTiers").and_then(Value::as_bool));
    own.unwrap_or_else(|| provider.catalog_tiers())
}

pub fn catalog_pick(
    provider: &dyn Provider,
    method: &str,
    (tier, weight): (&str, Option<&str>),
    models: &[domain::ModelOption],
) -> Option<String> {
    let usable: Vec<domain::ModelOption> = models.iter().filter(|model| !model.id.trim().is_empty()).cloned().collect();
    let tier = tier.trim().to_ascii_lowercase();
    let picked = provider.tier_pick((&tier, weight), method.trim(), &usable).and_then(|picked| {
        let found = usable.iter().find(|model| model.is_named(&picked));
        if found.is_none() {
            tracing::warn!(provider = provider.id(), picked, "a provider picked a model its catalog does not list");
        }
        found.map(|model| model.id.clone())
    });
    picked.or_else(|| usable.first().map(|model| model.id.clone()))
}

pub fn shown_name(provider: &dyn Provider, method: &str) -> Option<String> {
    let name = billing(provider, method)?.name.as_deref()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub const PERSON: &str = "person";
pub const SERVICE: &str = "service";

fn known(text: &str) -> Option<&'static str> {
    match text.trim() {
        PERSON => Some(PERSON),
        SERVICE => Some(SERVICE),
        _ => None,
    }
}

pub fn main_holder(provider: &dyn Provider) -> &'static str {
    let fallback = if provider.access().subscription() { PERSON } else { SERVICE };
    provider.holder().and_then(known).unwrap_or(fallback)
}

fn declared(provider: &dyn Provider, method: &str) -> Option<Value> {
    match provider.ways(domain::Language::English) {
        Value::Array(items) => items.into_iter().find(|item| item["key"].as_str().map(str::trim) == Some(method)),
        _ => None,
    }
}

pub fn method_of(provider: &dyn Provider, config: &Config) -> String {
    let method = config.method.trim();
    if !method.is_empty() || config.api_key.trim().is_empty() || !provider.access().subscription() {
        return method.to_owned();
    }
    match provider.ways(domain::Language::English) {
        Value::Array(items) if items.len() == 1 => {
            items[0]["key"].as_str().map(str::trim).unwrap_or_default().to_owned()
        }
        _ => String::new(),
    }
}

pub fn holder(provider: &dyn Provider, method: &str) -> &'static str {
    let method = method.trim();
    if method.is_empty() {
        return main_holder(provider);
    }
    declared(provider, method).and_then(|way| way["holder"].as_str().and_then(known)).unwrap_or(SERVICE)
}

pub fn shared(provider: &dyn Provider, method: &str) -> bool {
    let method = method.trim();
    if method.is_empty() {
        return provider.shared();
    }
    declared(provider, method).is_some_and(|way| way["shared"].as_bool().unwrap_or(false))
}

fn basis_named(text: &str) -> Option<Basis> {
    match Basis::of(text) {
        Basis::Unknown | Basis::Mixed => None,
        basis => Some(basis),
    }
}

pub fn basis(provider: &dyn Provider, config: &Config) -> Basis {
    let method = method_of(provider, config);
    let method = method.as_str();
    if method.is_empty() {
        return provider.basis();
    }
    let way = declared(provider, method);
    if let Some(named) = way.as_ref().and_then(|way| way["basis"].as_str()).and_then(basis_named) {
        return named;
    }
    if holder(provider, method) == SERVICE { Basis::Api } else { provider.basis() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::KEYED;

    #[test]
    fn a_way_without_a_method_is_the_main_way_and_keeps_the_provider_s_basis() {
        assert_eq!(main_holder(&KEYED), SERVICE);
        assert_eq!(holder(&KEYED, " "), SERVICE);
        assert_eq!(basis(&KEYED, &Config::default()), KEYED.basis());
        let undeclared = Config { method: "other".into(), ..Config::default() };
        assert_eq!(holder(&KEYED, "other"), SERVICE);
        assert_eq!(basis(&KEYED, &undeclared), Basis::Api);
        assert!(!shared(&KEYED, ""));
        assert!(!shared(&KEYED, "other"));
    }
}
