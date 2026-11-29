use app::ProviderSummary;
use axum::http::StatusCode;
use connectors::ownership::{Credential, Held};
use domain::Language;
use domain::provider::Access;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, Spoken, said};

#[derive(Debug, Clone)]
pub struct AiWay {
    pub method: Option<String>,
    pub label: String,
    pub button: String,
    pub site: String,
    pub sign_in: &'static str,
    pub fields: Value,
    pub holder: Credential,
    pub shared: bool,
}

fn listed(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items),
        _ => json!([]),
    }
}

fn holder_of(declared: Option<&str>, fallback: Credential) -> Credential {
    declared.and_then(Credential::parse).unwrap_or(fallback)
}

fn key_field(language: Language) -> Value {
    json!([{
        "name": "key", "label": language.pick("API key", "API key", "API key"),
        "kind": "text", "mono": true, "secret": true,
    }])
}

pub fn main_way(summary: &ProviderSummary, language: Language) -> AiWay {
    let (sign_in, fallback) = match summary.access {
        Access::Code => ("device", Credential::Person),
        Access::Browser => ("browser", Credential::Person),
        Access::Key => ("token", Credential::Service),
    };
    let mut fields = listed(app::provider_fields(summary.provider, language));
    if summary.access == Access::Key && fields.as_array().is_some_and(Vec::is_empty) {
        fields = key_field(language);
    }
    AiWay {
        method: None,
        label: String::new(),
        button: String::new(),
        site: String::new(),
        sign_in,
        fields,
        holder: holder_of(app::provider_holder(summary.provider), fallback),
        shared: app::provider_shared(summary.provider),
    }
}

fn declared_way(item: &Value) -> Option<AiWay> {
    let method = item["key"].as_str().map(str::trim).filter(|key| !key.is_empty())?.to_owned();
    let text = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
    Some(AiWay {
        method: Some(method),
        label: text("label"),
        button: text("button"),
        site: text("site"),
        sign_in: "token",
        fields: listed(item["fields"].clone()),
        holder: holder_of(item["holder"].as_str(), Credential::Service),
        shared: item["shared"].as_bool().unwrap_or(false),
    })
}

pub fn all(summary: &ProviderSummary, language: Language) -> Vec<AiWay> {
    let declared = match app::provider_ways(summary.provider, language) {
        Value::Array(items) => items.iter().filter_map(declared_way).collect(),
        _ => Vec::new(),
    };
    std::iter::once(main_way(summary, language)).chain(declared).collect()
}

fn admits(provider: &str, holder: &str, shared: bool) -> bool {
    let credential = Credential::parse(holder).unwrap_or(Credential::Service);
    crate::scope::ai_sign_in_policy().admits(provider, Held { credential, shared })
}

fn allows(summary: &ProviderSummary, way: &AiWay) -> bool {
    let held = Held { credential: way.holder, shared: way.shared };
    crate::scope::ai_sign_in_policy().admits(summary.provider.id(), held)
}

pub fn account_allowed(summary: &ProviderSummary, way: &str) -> bool {
    let provider = summary.provider;
    admits(provider.id(), app::way_holder(provider, way), app::way_shared(provider, way))
}

pub fn install_gate() {
    app::install_ai_gate(std::sync::Arc::new(admits));
}

pub fn allowed(summary: &ProviderSummary, language: Language) -> Vec<AiWay> {
    all(summary, language).into_iter().filter(|way| allows(summary, way)).collect()
}

pub fn chosen(summary: &ProviderSummary, language: Language, method: Option<&str>) -> ApiResult<AiWay> {
    let method = method.filter(|method| !method.is_empty());
    let found = all(summary, language).into_iter().find(|way| way.method.as_deref() == method);
    let way = found.ok_or_else(|| {
        ApiError::bad(said(
            "There is no such way to sign in.",
            "No existe esa forma de iniciar sesión.",
            "Não há essa forma de entrar.",
        ))
    })?;
    if !allows(summary, &way) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "sign_in_not_allowed", said_not_allowed()));
    }
    Ok(way)
}

fn said_not_allowed() -> Spoken {
    said(
        "Here AI providers connect with a service credential, like an API key your administrator created for the organization.",
        "Aquí los proveedores de IA se conectan con una credencial de servicio, como una API key que tu administrador creó para la organización.",
        "Aqui os provedores de IA se conectam com uma credencial de serviço, como uma API key que o seu administrador criou para a organização.",
    )
}

pub fn way_json(way: &AiWay) -> Value {
    json!({
        "key": way.method, "label": way.label, "button": way.button,
        "site": way.site, "signIn": way.sign_in, "fields": way.fields,
    })
}
