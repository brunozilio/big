use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Json};
use connectors::{AuthSpec, Presentation, ProviderDescriptor, SettingsSink, TokenField};
use domain::Language;
use domain::connection::{ConnectionId, ProviderKey};
use domain::principal::Principal;
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};
use sync::ConnectionState;

use crate::error::{ApiError, ApiResult, Spoken, done, json as reply, said};
use crate::marks::logo;
use crate::state::{Ctx, Shared};

fn group(descriptor: &ProviderDescriptor) -> String {
    let first = descriptor.capabilities.first().map(|capability| capability.as_str()).unwrap_or_default();
    or(first, descriptor.key.as_str().to_owned())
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

fn auth_fields(auth: &AuthSpec, language: Language) -> Vec<TokenField> {
    match auth {
        AuthSpec::Loopback(sign_in) => sign_in.0.fields(language),
        AuthSpec::Device(_) => Vec::new(),
        AuthSpec::Steps(sign_in) => sign_in.0.fields(language),
        AuthSpec::Token(spec) => spec.fields.clone(),
    }
}

fn sign_in_of(auth: &AuthSpec, language: Language) -> (&'static str, Value) {
    let kind = match auth {
        AuthSpec::Loopback(_) => "oauth",
        AuthSpec::Device(_) | AuthSpec::Steps(_) => "device",
        AuthSpec::Token(_) => "token",
    };
    (kind, fields_of(&auth_fields(auth, language)))
}

fn said_with(shared: &Shared, english: &str, spanish: &str, portuguese: &str, name: &str) -> String {
    shared.language().pick(english, spanish, portuguese).replace("{}", name)
}

fn or(text: &str, fallback: String) -> String {
    if text.is_empty() { fallback } else { text.to_owned() }
}

struct Way {
    method: Option<String>,
    label: String,
    button: String,
    site: String,
    auth: AuthSpec,
}

fn ways_of(shared: &Shared, descriptor: &ProviderDescriptor) -> Vec<Way> {
    let connectors = &shared.backend.connectors;
    let policy = crate::scope::sign_in_policy();
    let allowed = |held| policy.admits(descriptor.key.as_str(), held);
    let main = connectors.held(&descriptor.key).is_ok_and(allowed).then(|| Way {
        method: None,
        label: String::new(),
        button: String::new(),
        site: String::new(),
        auth: descriptor.auth.clone(),
    });
    let alternatives = connectors.alternatives(&descriptor.key, shared.language()).unwrap_or_default();
    let others = alternatives.into_iter().filter(|alternative| allowed(alternative.held())).map(|alternative| Way {
        method: Some(alternative.key),
        label: alternative.label,
        button: alternative.button,
        site: alternative.site,
        auth: alternative.auth,
    });
    main.into_iter().chain(others).collect()
}

fn offers_of(shared: &Shared, descriptor: &ProviderDescriptor, look: &Presentation, way: &Way) -> Value {
    let offered = shared.backend.connectors.offered(&descriptor.key, way.method.as_deref());
    let offered = offered.unwrap_or_else(|_| descriptor.clone());
    let named: Vec<&str> = offered.capabilities.iter().map(|capability| look.capability_label(capability.as_str())).collect();
    json!({ "capabilities": named, "actions": offered.actions.len() })
}

fn way_json(shared: &Shared, descriptor: &ProviderDescriptor, look: &Presentation, way: &Way) -> Value {
    let (sign_in, fields) = sign_in_of(&way.auth, shared.language());
    json!({
        "key": way.method, "label": way.label, "button": way.button,
        "site": way.site, "signIn": sign_in, "fields": fields, "offers": offers_of(shared, descriptor, look, way),
    })
}

fn picks_of(shared: &Shared, descriptor: &ProviderDescriptor, look: &Presentation) -> Vec<Value> {
    let capabilities: Vec<String> = descriptor.capabilities.iter().map(|capability| capability.as_str().to_owned()).collect();
    let defaults = connectors::picks::defaults();
    connectors::picks::declared(look, &capabilities, &defaults)
        .iter()
        .map(|spec| spec.shown(shared.language(), &descriptor.name))
        .collect()
}

fn provider_json(shared: &Shared, descriptor: &ProviderDescriptor) -> Option<Value> {
    let connectors = &shared.backend.connectors;
    let look = connectors.presentation(&descriptor.key, shared.language()).unwrap_or_default();
    let mut ways = ways_of(shared, descriptor).into_iter();
    let first = ways.next()?;
    let (sign_in, fields) = sign_in_of(&first.auth, shared.language());
    let alternatives: Vec<Value> = ways.map(|way| way_json(shared, descriptor, &look, &way)).collect();
    let name = &descriptor.name;
    let button = said_with(shared, "Sign in with {}", "Iniciar sesión con {}", "Entrar com {}", name);
    let site = said_with(shared, "from {}", "de {}", "do {}", name);
    let mut provider = json!({
        "key": descriptor.key.as_str(), "name": descriptor.name,
        "group": or(&look.group, group(descriptor)),
        "groupLabel": (!look.group_label.is_empty()).then_some(&look.group_label),
        "description": or(&look.description, said_with(shared, "Your {} account", "Tu cuenta de {}", "Sua conta {}", name)),
        "button": or(&first.button, or(&look.button, button)),
        "site": or(&first.site, or(&look.site, site)),
        "logo": logo(&descriptor.logo), "signIn": sign_in, "fields": fields, "multiple": true,
        "alternatives": alternatives, "offers": offers_of(shared, descriptor, &look, &first),
        "bindings": look.bindings,
        "custom": look.custom,
        "accountDescription": (!look.account_description.is_empty()).then_some(&look.account_description),
        "picks": picks_of(shared, descriptor, &look),
    });
    if let Some(method) = first.method {
        provider["method"] = json!(method);
        provider["label"] = json!(first.label);
    }
    Some(provider)
}

pub fn no_such_connection() -> Spoken {
    said("There is no such connection.", "No existe esa conexión.", "Não há essa conexão.")
}

fn declared_fields(shared: &Shared, provider: &str) -> Vec<TokenField> {
    let Ok(descriptor) = shared.backend.connectors.descriptor(&ProviderKey::from(provider)) else { return Vec::new() };
    ways_of(shared, descriptor).iter().flat_map(|way| auth_fields(&way.auth, shared.language())).collect()
}

fn recalled(declared: &[TokenField], record: &ConnectionRecord) -> serde_json::Map<String, Value> {
    let hidden = |name: &str| declared.iter().any(|field| field.secret && field.name == name);
    let kept = declared.iter().filter(|field| !hidden(&field.name)).filter_map(|field| {
        let value = if field.names {
            Some(record.label.as_str())
        } else if field.recalled {
            record.settings[&field.name].as_str()
        } else {
            None
        };
        value.filter(|value| !value.is_empty()).map(|value| (field.name.clone(), json!(value)))
    });
    kept.collect()
}

pub fn record_json(shared: &Shared, record: &ConnectionRecord, status: &str, viewer: &str) -> Value {
    let owner = shared.backend.store.owner_of(store::ownership::CONNECTION, &record.id);
    let theirs = owner.is_ok_and(|owner| crate::scope::manages(shared, viewer, &owner).unwrap_or(false));
    let mut told = json!({
        "id": record.id, "provider": record.provider, "label": record.label,
        "account": record.account.clone().unwrap_or_default(), "capabilities": record.capabilities, "status": status,
    });
    if theirs {
        let fields = recalled(&declared_fields(shared, &record.provider), record);
        if !fields.is_empty() {
            told["fields"] = Value::Object(fields);
        }
    }
    told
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
    let ai = crate::ai::listed(shared);
    let connectors = &shared.backend.connectors;
    let mut providers: Vec<Value> = descriptors
        .iter()
        .filter(|descriptor| !connectors.presentation(&descriptor.key, shared.language()).is_ok_and(|look| look.hidden))
        .filter_map(|descriptor| provider_json(shared, descriptor))
        .collect();
    providers.extend(ai.iter().filter_map(|summary| crate::ai::offered(summary, shared.language())));
    let records = shared.backend.store.connections_of(owner)?;
    let lapsed = connectors.keeper().lapsed();
    let mut connections: Vec<Value> =
        records.iter().map(|record| record_json(shared, record, status(shared, record, &lapsed), owner)).collect();
    connections.extend(ai.iter().flat_map(|summary| crate::ai::connections_of(summary, shared.language())));
    let kinds = orchestrator::kinds::listed(shared.language());
    let fields = orchestrator::kinds::fields(shared.language());
    Ok(json!({ "providers": providers, "connections": connections, "repositoryKinds": kinds, "repositoryFields": fields }))
}

pub fn announce(shared: &Shared) {
    shared.live.connections();
    crate::news::connections(shared);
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
        let again = body["connection"].as_str().filter(|id| !id.is_empty());
        let owner = match again {
            Some(id) => crate::scope::reconnected_owner(&ctx, &person, &provider, id)?,
            None => crate::scope::chosen_connection_owner(&ctx, &person, body["owner"].as_str())?,
        };
        let started = crate::sign_in::start(&ctx, &provider, &fields, body["method"].as_str(), person.owner()).await?;
        if let Some(flow) = started["flow"].as_str() {
            ctx.flows.own(flow, person.owner(), &owner, again)?;
        }
        return Ok(reply(started));
    }
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    let shared = Arc::clone(&ctx);
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).map(str::to_owned);
    let method = body["method"].as_str().map(str::to_owned);
    Ok(reply(
        blocking(move || {
            let asking = crate::ai::Asking { fields, method: method.as_deref(), host: host.as_deref() };
            crate::ai::start(&shared, &provider, asking)
        })
        .await?,
    ))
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

const NOTHING_RUNS: &str = "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn plain(text: &str) -> String {
    text.chars().fold(String::new(), |mut safe, letter| {
        match letter {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            other => safe.push(other),
        }
        safe
    })
}

fn failure(failed: &str, told: &str) -> Response {
    let page = format!("<!doctype html><meta charset=\"utf-8\"><p>{failed} {}</p>", plain(told));
    let headers = [
        (axum::http::header::CONTENT_SECURITY_POLICY, NOTHING_RUNS),
        (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, Html(page)).into_response()
}

pub async fn hopped(ctx: &Shared, query: &HashMap<String, String>, base: &str) -> (Response, bool) {
    let told = query.get("error_description").or(query.get("error")).cloned().unwrap_or_default();
    let waited = query
        .get("state")
        .cloned()
        .or_else(|| query.values().find(|value| ctx.flows.by_state(value).is_some()).cloned());
    let Some(state) = waited else {
        let failed = ctx.language().pick("The sign-in failed.", "El inicio de sesión falló.", "A entrada falhou.");
        return (failure(failed, &told), true);
    };
    let back = match (query.get("code"), told.is_empty()) {
        (Some(code), _) => crate::sign_in::callback(ctx, &state, code).await,
        (None, false) => crate::sign_in::refused(ctx, &state, &told).await,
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
            return Err(ApiError::missing(no_such_connection()));
        }
        ctx.backend.store.forget_owner(store::ownership::CONNECTION, &id)?;
        if let Err(error) = ctx.backend.connectors.keeper().store().remove(&ConnectionId::from(id.as_str())).await {
            tracing::warn!(error = %error.message, connection = %id, "the sign-in of a removed connection was not forgotten");
        }
    }
    let shared = Arc::clone(&ctx);
    let _ = tokio::task::spawn_blocking(move || announce(&shared)).await;
    Ok(done())
}

pub async fn call(State(ctx): State<Ctx>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult<Response> {
    let record = ctx.backend.store.connection(&id)?.ok_or_else(|| {
        ApiError::missing(no_such_connection())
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
        let learned = self.0.change_connection(connection.as_str(), |record| {
            record.settings = connectors::hub::filled(&record.settings, settings);
        });
        if let Err(error) = learned {
            tracing::warn!(%error, connection = %connection, "the settings learned for a connection could not be kept");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_connector_declares_is_recalled_and_a_secret_never_is() {
        let field = |name: &str, secret: bool| TokenField { recalled: true, ..TokenField::new(name, name, "", secret) };
        let declared = [
            TokenField { names: true, ..TokenField::new("title", "", "", false) },
            field("address", false),
            field("token", true),
            field("key", false),
            field("key", true),
            TokenField::setting("site", "", ""),
        ];
        let settings = json!({ "address": "https://a.test", "token": "t", "key": "k", "site": "eu", "title": "other" });
        let record = ConnectionRecord {
            id: "c1".into(),
            provider: "x".into(),
            label: "Mine".into(),
            account: None,
            capabilities: Vec::new(),
            settings,
        };
        assert_eq!(Value::Object(recalled(&declared, &record)), json!({ "title": "Mine", "address": "https://a.test" }));
    }
}
