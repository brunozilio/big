use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Json};
use connectors::ownership::{Holder, PersonalAccounts, may_connect};
use connectors::{AuthSpec, ProviderDescriptor, SettingsSink, TokenField};
use domain::Language;
use domain::connection::ConnectionId;
use domain::principal::Principal;
use domain::tenancy::Owner;
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};
use sync::ConnectionState;

use crate::error::{ApiError, ApiResult, Spoken, done, json as reply, said};
use crate::marks::logo;
use crate::state::{Ctx, Shared};

fn group(descriptor: &ProviderDescriptor) -> String {
    let first = descriptor.capabilities.first().map(|capability| capability.as_str()).unwrap_or_default();
    if first.is_empty() { "code".to_owned() } else { first.to_owned() }
}

fn fields_of(fields: &[TokenField]) -> Value {
    let fields: Vec<Value> = fields
        .iter()
        .map(|field| {
            let help = (!field.help.is_empty()).then_some(&field.help);
            let value = (!field.value.is_empty()).then_some(&field.value);
            let placeholder = (!field.placeholder.is_empty()).then_some(&field.placeholder);
            json!({
                "name": field.name, "label": field.label, "kind": "text", "mono": true,
                "secret": field.secret, "help": help, "value": value, "placeholder": placeholder,
                "optional": field.optional,
            })
        })
        .collect();
    Value::Array(fields)
}

fn sign_in_of(auth: &AuthSpec, language: Language) -> (&'static str, Value) {
    match auth {
        AuthSpec::Loopback(sign_in) => ("oauth", fields_of(&sign_in.0.fields(language))),
        AuthSpec::Device(_) => ("device", json!([])),
        AuthSpec::Steps(sign_in) => ("device", fields_of(&sign_in.0.fields(language))),
        AuthSpec::Token(spec) => ("token", fields_of(&spec.fields)),
    }
}

fn said_with(shared: &Shared, english: &str, spanish: &str, portuguese: &str, name: &str) -> String {
    shared.language().pick(english, spanish, portuguese).replace("{}", name)
}

fn or(text: &str, fallback: String) -> String {
    if text.is_empty() { fallback } else { text.to_owned() }
}

fn provider_json(shared: &Shared, descriptor: &ProviderDescriptor) -> Value {
    let connectors = &shared.backend.connectors;
    let look = connectors.presentation(&descriptor.key, shared.language()).unwrap_or_default();
    let (sign_in, fields) = sign_in_of(&descriptor.auth, shared.language());
    let alternatives: Vec<Value> = connectors
        .alternatives(&descriptor.key, shared.language())
        .unwrap_or_default()
        .iter()
        .map(|alternative| {
            let (sign_in, fields) = sign_in_of(&alternative.auth, shared.language());
            json!({
                "key": alternative.key, "label": alternative.label, "button": alternative.button,
                "site": alternative.site, "signIn": sign_in, "fields": fields,
            })
        })
        .collect();
    json!({
        "key": descriptor.key.as_str(), "name": descriptor.name,
        "group": or(&look.group, group(descriptor)),
        "description": or(&look.description, said_with(shared, "Your {} account", "Tu cuenta de {}", "Sua conta {}", &descriptor.name)),
        "button": or(&look.button, said_with(shared, "Sign in with {}", "Iniciar sesión con {}", "Entrar com {}", &descriptor.name)),
        "site": or(&look.site, said_with(shared, "from {}", "de {}", "do {}", &descriptor.name)),
        "logo": logo(&descriptor.logo), "signIn": sign_in, "fields": fields, "multiple": true,
        "alternatives": alternatives,
        "bindings": look.bindings,
        "custom": look.custom,
    })
}

pub fn record_json(record: &ConnectionRecord, status: &str) -> Value {
    json!({
        "id": record.id, "provider": record.provider, "label": record.label,
        "account": record.account.clone().unwrap_or_default(), "capabilities": record.capabilities, "status": status,
    })
}

fn status(shared: &Shared, record: &ConnectionRecord, lapsed: &BTreeSet<ConnectionId>) -> &'static str {
    let id = ConnectionId::from(record.id.as_str());
    if lapsed.contains(&id) {
        return "error";
    }
    let health = shared.backend.orchestrator.health();
    match health.map(|health| health.state(&id)) {
        Some(ConnectionState::NeedsReconnect { .. }) => "error",
        _ => "ok",
    }
}

pub fn listing(shared: &Shared, owner: &str) -> ApiResult<Value> {
    let descriptors: Vec<ProviderDescriptor> = shared.backend.connectors.descriptors().into_iter().cloned().collect();
    let ai = crate::ai::subscriptions(shared);
    let connectors = &shared.backend.connectors;
    let mut providers: Vec<Value> = descriptors
        .iter()
        .filter(|descriptor| !connectors.presentation(&descriptor.key, shared.language()).is_ok_and(|look| look.hidden))
        .map(|descriptor| provider_json(shared, descriptor))
        .collect();
    providers.extend(ai.iter().map(|summary| crate::ai::provider_json(summary, shared.language())));
    let records = shared.backend.store.connections_of(owner)?;
    let lapsed = connectors.keeper().lapsed();
    let mut connections: Vec<Value> =
        records.iter().map(|record| record_json(record, status(shared, record, &lapsed))).collect();
    connections.extend(ai.iter().flat_map(crate::ai::connections_of));
    let kinds = orchestrator::kinds::listed(shared.language());
    Ok(json!({ "providers": providers, "connections": connections, "repositoryKinds": kinds }))
}

pub fn announce(shared: &Shared) {
    let mut owners = vec![domain::principal::LOCAL_USER.to_owned()];
    owners.extend(shared.backend.store.user_ids().unwrap_or_default());
    owners.sort();
    owners.dedup();
    for owner in owners {
        if let Ok(listed) = listing(shared, &owner) {
            shared.live.connections(&owner, listed);
        }
    }
}

fn owner_for(shared: &Shared, person: &Principal, body: &Value) -> ApiResult<String> {
    let requested = body["owner"].as_str().filter(|text| !text.is_empty() && *text != person.owner());
    let Some(requested) = requested else {
        return personal(person);
    };
    let owner = Owner::parse(requested).ok_or_else(|| ApiError::bad(said_owner_unknown()))?;
    if crate::scope::access_of(shared, person)?.can_manage(&owner) {
        Ok(owner.key())
    } else {
        Err(crate::scope::not_allowed())
    }
}

fn personal(person: &Principal) -> ApiResult<String> {
    if may_connect(PersonalAccounts::configured(), Holder::Personal) {
        return Ok(person.owner().to_owned());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "personal_accounts_denied",
        said(
            "Your administrator does not allow connecting personal accounts. Connect it for a team or the organization.",
            "Tu administrador no permite conectar cuentas personales. Conéctala para un equipo o para la organización.",
            "Seu administrador não permite conectar contas pessoais. Conecte para um time ou para a organização.",
        ),
    ))
}

fn said_owner_unknown() -> Spoken {
    said(
        "The owner must be the organization or a team.",
        "El dueño debe ser la organización o un equipo.",
        "O dono precisa ser a organização ou um time.",
    )
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(ApiError::failed)?
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let shared = Arc::clone(&ctx);
    Ok(reply(blocking(move || listing(&shared, person.owner())).await?))
}

fn is_connector(shared: &Shared, provider: &str) -> bool {
    shared.backend.connectors.descriptors().iter().any(|descriptor| descriptor.key.as_str() == provider)
}

pub async fn start(
    State(ctx): State<Ctx>,
    Path(provider): Path<String>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> ApiResult<Response> {
    let body = body.map(|Json(body)| body).unwrap_or(Value::Null);
    let fields = body["fields"].clone();
    if is_connector(&ctx, &provider) {
        let owner = owner_for(&ctx, &person, &body)?;
        let started = crate::sign_in::start(&ctx, &provider, &fields, body["method"].as_str(), &owner).await?;
        if let Some(flow) = started["flow"].as_str() {
            ctx.flows.own(flow, person.owner());
        }
        return Ok(reply(started));
    }
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    let shared = Arc::clone(&ctx);
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).map(str::to_owned);
    Ok(reply(blocking(move || crate::ai::start(&shared, &provider, fields, host.as_deref())).await?))
}

pub async fn poll(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    let flow = body["flow"].as_str().ok_or_else(|| {
        ApiError::bad(said("Say which sign-in.", "Indica qué inicio de sesión.", "Diga qual entrada."))
    })?;
    Ok(reply(crate::sign_in::poll(&ctx, flow, body["choice"].as_str()).await?))
}

pub async fn callback(State(ctx): State<Ctx>, Query(query): Query<HashMap<String, String>>) -> Response {
    answered(&ctx, &query, &crate::auth::settings::base_path()).await
}

pub async fn answered(ctx: &Shared, query: &HashMap<String, String>, base: &str) -> Response {
    hopped(ctx, query, base).await.0
}

pub async fn hopped(ctx: &Shared, query: &HashMap<String, String>, base: &str) -> (Response, bool) {
    let told = query.get("error_description").or(query.get("error")).cloned().unwrap_or_default();
    let waited = query
        .get("state")
        .cloned()
        .or_else(|| query.values().find(|value| ctx.flows.by_state(value).is_some()).cloned());
    let Some(state) = waited else {
        let failed = ctx.language().pick("The sign-in failed.", "El inicio de sesión falló.", "A entrada falhou.");
        return (Html(format!("<!doctype html><meta charset=\"utf-8\"><p>{failed} {told}</p>")).into_response(), true);
    };
    let back = match (query.get("code"), told.is_empty()) {
        (Some(code), _) => crate::sign_in::callback(ctx, &state, code).await,
        (None, false) => crate::sign_in::refused(ctx, &state, &told),
        (None, true) => match crate::sign_in::proceeded(ctx, &state, query).await {
            Ok(crate::sign_in::Hop::Away(url)) => return (Redirect::to(&url).into_response(), false),
            Ok(crate::sign_in::Hop::Back(back)) => Ok(back),
            Err(error) => Err(error),
        },
    };
    let answer = match back {
        Ok(back) => Redirect::to(&format!("{base}{back}")).into_response(),
        Err(error) => error.into_response(),
    };
    (answer, true)
}

pub async fn remove(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    if id.starts_with(crate::ai::PREFIX) {
        let shared = Arc::clone(&ctx);
        blocking(move || crate::ai::disconnect(&shared, &id)).await?;
    } else {
        if !ctx.backend.store.delete_connection(&id)? {
            return Err(ApiError::missing(said(
                "There is no such connection.",
                "No existe esa conexión.",
                "Não há essa conexão.",
            )));
        }
        ctx.backend.store.forget_owner(store::ownership::CONNECTION, &id)?;
        let _ = ctx.backend.connectors.keeper().store().remove(&ConnectionId::from(id.as_str())).await;
    }
    let shared = Arc::clone(&ctx);
    let _ = tokio::task::spawn_blocking(move || announce(&shared)).await;
    Ok(done())
}

pub async fn call(State(ctx): State<Ctx>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult<Response> {
    let record = ctx.backend.store.connection(&id)?.ok_or_else(|| {
        ApiError::missing(said("There is no such connection.", "No existe esa conexión.", "Não há essa conexão."))
    })?;
    let action = body["action"]
        .as_str()
        .ok_or_else(|| ApiError::bad(said("Say the action.", "Indica la acción.", "Diga a ação.")))?;
    let result = crate::calls::run(&ctx, &record, action, &body["args"]).await;
    if let Err(error) = &result
        && error.status == axum::http::StatusCode::BAD_GATEWAY
    {
        tracing::warn!(connection = %id, %action, message = %error.message, "a read for the page failed");
    }
    Ok(reply(result?))
}

#[derive(Debug)]
pub struct StoredSettings(pub Arc<Store>);

impl SettingsSink for StoredSettings {
    fn learned(&self, connection: &ConnectionId, settings: &Value) {
        let Ok(Some(mut record)) = self.0.connection(connection.as_str()) else { return };
        record.settings = connectors::hub::filled(&record.settings, settings);
        if let Err(error) = self.0.save_connection(&record) {
            tracing::warn!(%error, connection = %connection, "the settings learned for a connection could not be kept");
        }
    }
}
