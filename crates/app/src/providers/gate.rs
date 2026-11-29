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
