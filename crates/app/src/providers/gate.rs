use std::sync::{Arc, RwLock};

use domain::provider::ModelProvider;

pub type Gate = Arc<dyn Fn(&str, &str, bool) -> bool + Send + Sync>;

static GATE: RwLock<Option<Gate>> = RwLock::new(None);

pub fn install(gate: Gate) {
    if let Ok(mut held) = GATE.write() {
        *held = Some(gate);
    }
}

pub fn holder(provider: ModelProvider, way: &str) -> &'static str {
    agent_engine::providers::find(provider)
        .map_or(llm_providers::ways::SERVICE, |found| llm_providers::ways::holder(found, way))
}

pub fn shared(provider: ModelProvider, way: &str) -> bool {
    agent_engine::providers::find(provider).is_some_and(|found| llm_providers::ways::shared(found, way))
}

pub fn allows(provider: ModelProvider, way: &str) -> bool {
    let gate = GATE.read().ok().and_then(|held| held.clone());
    gate.is_none_or(|gate| gate(provider.id(), holder(provider, way), shared(provider, way)))
}

pub fn refusal(provider: ModelProvider, language: domain::Language) -> String {
    let name = agent_engine::providers::name(provider);
    language.pick(
        format!(
            "{name} is connected with a person's own subscription, which this shared server does not use: ask an administrator to connect it with a service credential, like an API key of the organization."
        ),
        format!(
            "{name} está conectado con la suscripción personal de alguien, que este servidor compartido no usa: pide a un administrador que lo conecte con una credencial de servicio, como una API key de la organización."
        ),
        format!(
            "{name} está conectado com a assinatura pessoal de alguém, que este servidor compartilhado não usa: peça a um administrador que o conecte com uma credencial de serviço, como uma API key da organização."
        ),
    )
}

fn text(item: &serde_json::Value, key: &str) -> String {
    item[key].as_str().map(str::trim).unwrap_or_default().to_owned()
}

pub fn way_named(ways: &serde_json::Value, way: &str) -> (String, String) {
    let listed = ways.as_array().map(Vec::as_slice).unwrap_or_default();
    let way = way.trim();
    let found = match listed {
        [only] if way.is_empty() => Some(only),
        _ => listed.iter().find(|item| text(item, "key") == way),
    };
    let Some(found) = found else { return (way.to_owned(), String::new()) };
    let name = Some(text(found, "name")).filter(|name| !name.is_empty()).unwrap_or_else(|| text(found, "label"));
    (text(found, "key"), name)
}

pub fn within_policy(provider: ModelProvider, model: &str) -> bool {
    within(&domain::data_policy::Requires::configured(), provider, model)
}

fn within(requires: &domain::data_policy::Requires, provider: ModelProvider, model: &str) -> bool {
    agent_engine::data_gate::unmet(requires, model, provider).is_none()
}

pub fn account_shown(provider: ModelProvider, account: &str) -> String {
    agent_engine::providers::find(provider).map_or_else(|| account.to_owned(), |found| found.account_name(account))
}

pub fn way_shown(provider: ModelProvider, way: &str, language: domain::Language) -> (String, String) {
    let found = agent_engine::providers::find(provider);
    let main = found.and_then(|found| found.main_way_name(language)).filter(|_| way.trim().is_empty());
    if let Some(name) = main {
        return (String::new(), name);
    }
    let ways = found.map(|found| found.ways(language)).unwrap_or_default();
    way_named(&ways, way)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{way_named, within};

    #[test]
    fn a_model_is_offered_only_where_the_data_policy_allows_it() {
        llm_providers::testing::install();
        let eu = domain::data_policy::Requires { regions: Some(vec!["eu".into()]), ..Default::default() };
        let (near, far) = (domain::ModelProvider::new("keyed"), domain::ModelProvider::new("keyed-too"));
        assert!(!within(&eu, near, "m"), "outside the region");
        assert!(within(&eu, far, "m"));
        assert!(within(&domain::data_policy::Requires::default(), near, "m"), "no policy, every model");
    }

    #[test]
    fn a_way_is_shown_by_the_short_name_or_the_label_its_provider_declares() {
        let ways = json!([{ "key": "one", "name": "One", "label": "Use the first way" }, { "key": "two", "label": "Second" }]);
        assert_eq!(way_named(&ways, "one"), ("one".into(), "One".into()));
        assert_eq!(way_named(&ways, " two "), ("two".into(), "Second".into()));
        assert_eq!(way_named(&ways, "three"), ("three".into(), String::new()));
        assert_eq!(way_named(&json!([{ "key": "solo", "label": "Solo" }]), ""), ("solo".into(), "Solo".into()));
        assert_eq!(way_named(&serde_json::Value::Null, ""), (String::new(), String::new()));
    }
}
