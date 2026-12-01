use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::{ModelProvider, ProviderSummary, SignedIn};
use axum::http::StatusCode;
use domain::Language;
use serde_json::{Value, json};

use crate::ai_ways::AiWay;
use crate::error::{ApiError, ApiResult, said};
use crate::sign_in::{Stage, Waiting};
use crate::state::{Shared, held};

pub const PREFIX: &str = "ai:";
pub const GROUP: &str = "ai";
const FIRST_STEP: Duration = Duration::from_secs(20);

#[derive(Debug, Default)]
struct Progress {
    authorize: Option<(String, Option<String>)>,
    ended: Option<Result<Value, String>>,
}

#[derive(Debug, Clone, Default)]
pub struct AiFlow {
    progress: Arc<Mutex<Progress>>,
}

pub fn listed(shared: &Shared) -> Vec<ProviderSummary> {
    shared.backend.client.providers().unwrap_or_default()
}

fn or(text: &str, fallback: String) -> String {
    if text.is_empty() { fallback } else { text.to_owned() }
}

fn described(summary: &ProviderSummary, language: Language, ways: Vec<AiWay>) -> Value {
    let mut ways = ways.into_iter();
    let first = ways.next().unwrap_or_else(|| crate::ai_ways::main_way(summary, language));
    let alternatives: Vec<Value> = ways.map(|way| crate::ai_ways::way_json(&way)).collect();
    let name = if summary.label.is_empty() { summary.name.as_str() } else { summary.label.as_str() };
    let logo = if summary.logo.is_empty() { summary.provider.id() } else { summary.logo.trim() };
    let button = language.pick(format!("Sign in with {name}"), format!("Iniciar sesión con {name}"), format!("Entrar com {name}"));
    let site = language.pick(format!("from {name}"), format!("de {name}"), format!("do {name}"));
    let mut provider = json!({
        "key": summary.provider.id(), "name": name, "group": GROUP,
        "groupLabel": language.pick("AI providers", "Proveedores de IA", "Provedores de IA"),
        "description": language.pick(format!("Your {name} account"), format!("Tu cuenta de {name}"), format!("Sua conta {name}")),
        "logo": logo, "button": or(&first.button, button), "site": or(&first.site, site),
        "signIn": first.sign_in, "fields": first.fields, "multiple": true, "alternatives": alternatives, "ai": true,
    });
    if app::keeps_locals(summary.provider) {
        provider["locals"] = json!(true);
    }
    if let Some(method) = first.method {
        provider["method"] = json!(method);
        provider["label"] = json!(first.label);
    }
    provider
}

pub fn provider_json(summary: &ProviderSummary, language: Language) -> Value {
    described(summary, language, crate::ai_ways::allowed(summary, language))
}

pub fn offered(summary: &ProviderSummary, language: Language) -> Option<Value> {
    let ways = crate::ai_ways::allowed(summary, language);
    (!ways.is_empty()).then(|| described(summary, language, ways))
}

fn not_used(name: &str, language: Language) -> String {
    language.pick(
        format!("{name} here connects with a service credential: this person's own subscription is not used by runs."),
        format!("Aquí {name} se conecta con una credencial de servicio: las ejecuciones no usan esta suscripción personal."),
        format!("Aqui o {name} se conecta com uma credencial de serviço: as execuções não usam esta assinatura pessoal."),
    )
}

pub fn connections_of(summary: &ProviderSummary, language: Language) -> Vec<Value> {
    let provider = summary.provider.id();
    let mut accounts = summary.accounts.clone();
    if accounts.is_empty() {
        accounts.extend(summary.account.clone());
    }
    accounts
        .iter()
        .map(|account| {
            let key = if account.id.is_empty() { &account.label } else { &account.id };
            let label = if summary.label.is_empty() { &summary.name } else { &summary.label };
            let used = crate::ai_ways::account_allowed(summary, &account.way);
            let status = if !used { "blocked" } else if account.lapsed { "error" } else { "ok" };
            let mut connection = json!({
                "id": format!("{PREFIX}{provider}:{key}"), "provider": provider, "label": label,
                "account": app::account_shown(summary.provider, &account.label), "capabilities": ["ai"], "status": status,
            });
            if !used {
                connection["reason"] = json!(not_used(label, language));
            }
            connection
        })
        .collect()
}

fn known(shared: &Shared, provider: &str) -> ApiResult<ProviderSummary> {
    let found = listed(shared).into_iter().find(|summary| summary.provider.id() == provider);
    found.ok_or_else(|| {
        ApiError::missing(said("There is no such provider.", "No existe ese proveedor.", "Não há esse provedor."))
    })
}

fn connected(provider: &str, listed: &[ProviderSummary], language: Language) -> Result<Value, String> {
    let lost = || {
        language
            .pick(
                "The provider did not stay connected.",
                "El proveedor no quedó conectado.",
                "O provedor não ficou conectado.",
            )
            .to_owned()
    };
    let summary = listed.iter().find(|summary| summary.provider.id() == provider).ok_or_else(lost)?;
    connections_of(summary, language).into_iter().last().ok_or_else(lost)
}

struct Asked {
    provider: ModelProvider,
    back: String,
    fields: Value,
}

fn run(client: &app::Client, asked: Asked, flow: &AiFlow, shared: &Shared) {
    let Asked { provider, back, fields } = asked;
    let language = shared.language();
    let progress = Arc::clone(&flow.progress);
    let signed = client.sign_in_returning(provider, &back, fields, |url, code| {
        held(&progress).authorize = Some((url.to_owned(), code.map(str::to_owned)));
    });
    let ended = match signed {
        Ok(SignedIn::Connected(listed)) => connected(provider.id(), &listed, language),
        Ok(SignedIn::PortBusy { port, .. }) => Err(language.pick(
            format!("The sign-in port {port} is taken by another program."),
            format!("El puerto {port} del inicio de sesión está ocupado por otro programa."),
            format!("A porta {port} do login está ocupada por outro programa."),
        )),
        Err(error) => Err(error.to_string()),
    };
    if let Some((url, _)) = held(&flow.progress).authorize.clone() {
        crate::relay::forget(shared, &url);
    }
    held(&flow.progress).ended = Some(ended);
}

fn is_local(host: &str) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, port)| if port.ends_with(']') { host } else { name });
    matches!(name, "localhost" | "127.0.0.1" | "[::1]")
}

fn origin(shared: &Shared, host: Option<&str>) -> String {
    if crate::scope::shared_mode() {
        return crate::auth::settings::public_base(shared.port);
    }
    match host.filter(|host| is_local(host)) {
        Some(host) => format!("http://{host}"),
        None => format!("http://127.0.0.1:{}", shared.port),
    }
}

fn pasted(shared: &Shared, summary: &ProviderSummary, method: Option<&str>, fields: Value) -> ApiResult<Value> {
    let listed = shared.backend.client.connect_provider(summary.provider, method, fields).map_err(|error| ApiError::bad(error.to_string()))?;
    let connection = connected(summary.provider.id(), &listed, shared.language()).map_err(ApiError::upstream)?;
    let flow = AiFlow::default();
    held(&flow.progress).ended = Some(Ok(connection));
    let id = shared.flows.open(summary.provider.id(), Waiting::Ai(flow))?;
    Ok(json!({ "flow": id, "kind": "token" }))
}

pub struct Asking<'a> {
    pub fields: Value,
    pub method: Option<&'a str>,
    pub host: Option<&'a str>,
}

pub fn start(shared: &Arc<Shared>, provider: &str, asking: Asking<'_>) -> ApiResult<Value> {
    let Asking { fields, method, host } = asking;
    let summary = known(shared, provider)?;
    let way = crate::ai_ways::chosen(&summary, shared.language(), method)?;
    if way.sign_in == "token" {
        return pasted(shared, &summary, way.method.as_deref(), fields);
    }
    let client = shared.backend.client.sibling().map_err(ApiError::failed)?;
    let flow = AiFlow::default();
    let id = shared.flows.open(provider, Waiting::Ai(flow.clone()))?;
    let back = format!("{}{}", origin(shared, host), crate::sign_in::back_to(provider, &id));
    let running = flow.clone();
    let asked = Asked { provider: summary.provider, back, fields };
    let with = Arc::clone(shared);
    std::thread::Builder::new()
        .name("ai-sign-in".into())
        .spawn(move || run(&client, asked, &running, &with))
        .map_err(ApiError::failed)?;
    let began = Instant::now();
    while began.elapsed() < FIRST_STEP {
        let (authorize, ended) = {
            let progress = held(&flow.progress);
            (progress.authorize.clone(), progress.ended.clone())
        };
        match ended {
            Some(Err(message)) => return Err(ApiError::upstream(message)),
            Some(Ok(_)) => return Ok(json!({ "flow": id, "kind": "token" })),
            None => {}
        }
        if let Some((url, code)) = authorize {
            return Ok(match code {
                Some(code) => {
                    json!({ "flow": id, "kind": "device", "url": url, "code": code, "expiresIn": 900, "interval": 2 })
                }
                None => {
                    let mut answer =
                        json!({ "flow": id, "kind": "redirect", "url": url, "returns": true, "paste": false });
                    if let Some(relay) = crate::relay::for_ai(shared, &url) {
                        answer["relay"] = relay;
                    }
                    answer
                }
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(ApiError::new(
        StatusCode::BAD_GATEWAY,
        "upstream",
        said(
            "The provider did not answer in time.",
            "El proveedor no respondió a tiempo.",
            "O provedor não respondeu a tempo.",
        ),
    ))
}

pub fn poll(shared: &Shared, flow: &AiFlow) -> Stage {
    let ended = held(&flow.progress).ended.clone();
    match ended {
        None => Stage::Waiting(Waiting::Ai(flow.clone())),
        Some(Ok(connection)) => {
            crate::connections::announce(shared);
            Stage::Done(connection)
        }
        Some(Err(message)) => Stage::Failed(message),
    }
}

pub fn disconnect(shared: &Shared, id: &str) -> ApiResult<()> {
    let rest = id.strip_prefix(PREFIX).ok_or_else(|| {
        ApiError::missing(said("There is no such connection.", "No existe esa conexión.", "Não há essa conexão."))
    })?;
    let (provider, account) = rest.split_once(':').unwrap_or((rest, ""));
    let summary = known(shared, provider)?;
    let client = &shared.backend.client;
    let several = summary.accounts.len() > 1;
    let removed = if several && !account.is_empty() {
        client.remove_account(summary.provider, account)
    } else {
        client.disconnect_provider(summary.provider)
    };
    removed.map(|_| ()).map_err(ApiError::failed)
}

#[cfg(test)]
mod tests {
    use super::is_local;

    #[test]
    fn only_the_local_machine_is_a_place_to_come_back_to() {
        assert!(is_local("127.0.0.1:7999"));
        assert!(is_local("localhost:5173"));
        assert!(is_local("localhost"));
        assert!(is_local("[::1]:7999"));
        assert!(!is_local("evil.test:7999"));
        assert!(!is_local("localhost.evil.test"));
    }
}
