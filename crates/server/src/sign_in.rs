use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use connectors::{
    AccountOption, Answered, AuthSpec, Authorization, DeviceApp, DeviceCode, Grant, Loopback, Polled, Proceeded,
    ProviderDescriptor, Started, Stepped,
};
use domain::Language;
use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use serde_json::{Value, json};
use store::ConnectionRecord;

use crate::ai::AiFlow;
use crate::attachments::random_id;
use crate::error::{ApiError, ApiResult, Spoken, said};
use crate::state::{Shared, held};

const FLOW_LASTS: Duration = Duration::from_secs(1800);

#[derive(Debug, Clone)]
pub enum Waiting {
    Redirect { sign_in: Loopback, authorization: Authorization },
    Device { app: DeviceApp, code: DeviceCode },
    Steps { sign_in: Stepped, started: Started },
    Ai(AiFlow),
}

#[derive(Debug, Clone)]
pub enum Stage {
    Waiting(Waiting),
    Granted(Grant),
    Choose { grant: Grant, options: Vec<AccountOption> },
    Done(Value),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Flow {
    pub provider: String,
    pub stage: Stage,
    pub started: Instant,
    pub method: Option<String>,
    pub fields: Value,
    pub owner: String,
    pub holder: String,
    pub connection: Option<String>,
}

#[derive(Debug, Default)]
pub struct Flows(Mutex<HashMap<String, Flow>>);

impl Flows {
    pub fn open(&self, provider: &str, waiting: Waiting) -> ApiResult<String> {
        self.open_with(provider, waiting, None, Value::Null)
    }

    pub fn open_with(
        &self,
        provider: &str,
        waiting: Waiting,
        method: Option<&str>,
        fields: Value,
    ) -> ApiResult<String> {
        self.opened(provider, Stage::Waiting(waiting), method, fields)
    }

    pub fn granted(&self, provider: &str, grant: Grant, method: Option<&str>, fields: Value) -> ApiResult<String> {
        self.opened(provider, Stage::Granted(grant), method, fields)
    }

    fn opened(&self, provider: &str, stage: Stage, method: Option<&str>, fields: Value) -> ApiResult<String> {
        let id = random_id()?;
        let mut flows = held(&self.0);
        flows.retain(|_, flow| flow.started.elapsed() < FLOW_LASTS);
        let flow = Flow {
            provider: provider.to_owned(),
            stage,
            started: Instant::now(),
            method: method.map(str::to_owned),
            fields,
            owner: domain::principal::LOCAL_USER.to_owned(),
            holder: domain::principal::LOCAL_USER.to_owned(),
            connection: None,
        };
        flows.insert(id.clone(), flow);
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<Flow> {
        held(&self.0).get(id).cloned()
    }

    pub fn own(&self, id: &str, person: &str, holder: &str, connection: Option<&str>) {
        if let Some(flow) = held(&self.0).get_mut(id) {
            person.clone_into(&mut flow.owner);
            holder.clone_into(&mut flow.holder);
            flow.connection = connection.map(str::to_owned);
        }
    }

    pub fn set(&self, id: &str, stage: Stage) {
        if let Some(flow) = held(&self.0).get_mut(id) {
            flow.stage = stage;
        }
    }

    pub fn by_state(&self, state: &str) -> Option<String> {
        let flows = held(&self.0);
        flows
            .iter()
            .find(|(_, flow)| {
                matches!(&flow.stage, Stage::Waiting(Waiting::Redirect { authorization, .. }) if authorization.state == state)
            })
            .map(|(id, _)| id.clone())
    }

    pub fn listening(&self, origin: &str) -> Option<String> {
        let flows = held(&self.0);
        flows
            .iter()
            .find(|(_, flow)| {
                matches!(&flow.stage, Stage::Waiting(Waiting::Redirect { sign_in, authorization })
                    if sign_in.0.listens() && origin_of(&authorization.url).is_some_and(|opened| opened == origin))
            })
            .map(|(id, _)| id.clone())
    }
}

pub fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

fn descriptor(shared: &Shared, provider: &str) -> ApiResult<ProviderDescriptor> {
    let key = ProviderKey::from(provider);
    shared.backend.connectors.descriptor(&key).cloned().map_err(|_| {
        ApiError::missing(said("There is no such provider.", "No existe ese proveedor.", "Não há esse provedor."))
    })
}

fn chosen_auth(shared: &Shared, found: &ProviderDescriptor, method: Option<&str>) -> ApiResult<AuthSpec> {
    let connectors = &shared.backend.connectors;
    let (auth, held) = match method.filter(|method| !method.is_empty()) {
        None => (found.auth.clone(), connectors.held(&found.key).map_err(|_| no_such_way())?),
        Some(method) => {
            let alternatives = connectors.alternatives(&found.key, shared.language()).unwrap_or_default();
            let alternative = alternatives.into_iter().find(|alternative| alternative.key == method);
            let alternative = alternative.ok_or_else(no_such_way)?;
            let held = alternative.held();
            (alternative.auth, held)
        }
    };
    if !crate::scope::sign_in_policy().admits(found.key.as_str(), held) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "sign_in_not_allowed", said_not_allowed()));
    }
    Ok(auth)
}

fn no_such_way() -> ApiError {
    ApiError::bad(said(
        "There is no such way to sign in.",
        "No existe esa forma de iniciar sesión.",
        "Não há essa forma de entrar.",
    ))
}

fn said_not_allowed() -> Spoken {
    said(
        "Here connections use a service account credential. Sign in with the credential your administrator set up.",
        "Aquí las conexiones usan la credencial de una cuenta de servicio. Entra con la credencial que configuró tu administrador.",
        "Aqui as conexões usam a credencial de uma conta de serviço. Entre com a credencial que o seu administrador configurou.",
    )
}

fn expired() -> Spoken {
    said("That sign-in expired.", "Ese inicio de sesión expiró.", "Essa entrada expirou.")
}

fn refused_text(language: Language) -> String {
    language
        .pick("The sign-in was refused.", "El inicio de sesión fue rechazado.", "A entrada foi recusada.")
        .to_owned()
}

fn unknown_provider(language: Language) -> Stage {
    Stage::Failed(language.pick("Unknown provider.", "Proveedor desconocido.", "Provedor desconhecido.").to_owned())
}

fn missing_client(found: &ProviderDescriptor, auth: &AuthSpec, language: Language) -> Option<String> {
    let client_id = match auth {
        AuthSpec::Device(app) => app.client_id.as_str(),
        AuthSpec::Steps(_) | AuthSpec::Loopback(_) | AuthSpec::Token(_) => return None,
    };
    client_id.trim().is_empty().then(|| {
        let name = &found.name;
        let section = connectors::config::subtable(connectors::config::SPACE, found.key.as_str());
        language.pick(
            format!("The {name} client id is missing: fill in the [{section}] section of config.toml."),
            format!("Falta el client id de {name}: completa la sección [{section}] de config.toml."),
            format!("Falta o client id do {name}: preencha a seção [{section}] do config.toml."),
        )
    })
}

pub async fn start(
    shared: &crate::state::Ctx,
    provider: &str,
    fields: &Value,
    method: Option<&str>,
    person: &str,
) -> ApiResult<Value> {
    let found = descriptor(shared, provider)?;
    let auth = chosen_auth(shared, &found, method)?;
    if let Some(told) = missing_client(&found, &auth, shared.language()) {
        return Err(ApiError::bad(told));
    }
    let http = shared.backend.connectors.http();
    let opened = |waiting: Waiting| shared.flows.open_with(provider, waiting, method, fields.clone());
    match &auth {
        AuthSpec::Loopback(sign_in) => {
            let sign_in = sign_in.entered(fields, shared.language()).map_err(ApiError::bad)?;
            if let Some(grant) = sign_in.0.without_sign_in(http).await? {
                let flow = shared.flows.granted(provider, grant, method, fields.clone())?;
                return Ok(json!({ "flow": flow, "kind": "token" }));
            }
            let (authorization, watcher) = redirected(shared, &sign_in, person).await?;
            let url = authorization.url.clone();
            let relay = crate::relay::for_connector(shared.port, &authorization.redirect_uri);
            let returns = !sign_in.0.listens();
            let flow = opened(Waiting::Redirect { sign_in, authorization })?;
            let watched = watcher
                .is_some_and(|(device, port)| shared.backend.devices.push(&device, &json!({ "type": "sign-in", "flow": flow, "url": url, "listen": port })));
            let mut answer = json!({
                "flow": flow, "kind": "redirect", "url": url, "paste": relay.is_some(), "returns": returns, "opened": watched,
            });
            if let Some(relay) = relay {
                answer["relay"] = relay;
            }
            Ok(answer)
        }
        AuthSpec::Device(app) => {
            let code = app.start(http).await?;
            let answer = device_answer(&code);
            let flow = opened(Waiting::Device { app: app.clone(), code })?;
            Ok(with_flow(answer, &flow))
        }
        AuthSpec::Steps(sign_in) => {
            let started =
                sign_in.0.start(http, fields, shared.language()).await.map_err(|error| ApiError::bad(error.message))?;
            let mut answer = device_answer(&started.code);
            let capture = started.capture.clone();
            let rename: Vec<Value> = started
                .rename
                .iter()
                .map(|rule| json!({ "find": rule.find, "replace": brand::text(&rule.replace) }))
                .collect();
            let flow = opened(Waiting::Steps { sign_in: sign_in.clone(), started })?;
            answer["opened"] =
                json!(watched(shared, person, &flow, answer["url"].as_str().unwrap_or_default(), &capture, &rename));
            Ok(with_flow(answer, &flow))
        }
        AuthSpec::Token(spec) => {
            let token = spec.access_token(fields, shared.language()).map_err(ApiError::bad)?;
            let flow = shared.flows.granted(provider, Grant::bearer(&token), method, spec.settings(fields))?;
            Ok(json!({ "flow": flow, "kind": "token" }))
        }
    }
}

fn here_only(language: Language) -> String {
    language.pick(
        "This sign-in hands the account to the app through a paired device that opens sign-ins. Pair one in Settings, Devices, or use the token instead.",
        "Este inicio de sesión entrega la cuenta a la app a través de un dispositivo vinculado que abre inicios de sesión. Vincula uno en Configuración, Dispositivos, o usa el token.",
        "Esta entrada entrega a conta ao app por um dispositivo pareado que abre entradas. Pareie um em Configurações, Dispositivos, ou use o token.",
    )
    .to_owned()
}

type Watcher = Option<(String, u16)>;

async fn redirected(
    shared: &crate::state::Ctx,
    sign_in: &Loopback,
    owner: &str,
) -> ApiResult<(Authorization, Watcher)> {
    let http = shared.backend.connectors.http();
    if crate::scope::shared_mode() && sign_in.0.listens() {
        let device = listening_device(shared, owner)?;
        let port = sign_in.0.callback_ports().map_or(shared.port, |(from, _)| from);
        let authorization = sign_in.0.begin_at(http, shared.port, Some(port)).await?;
        return Ok((authorization, Some((device, port))));
    }
    let mut callback = None;
    let shared_mode = crate::scope::shared_mode();
    if let Some((from, to)) = sign_in.0.callback_ports().filter(|(from, _)| *from != shared.port && !shared_mode) {
        callback = Some(crate::callback_port::open(shared, from, to).await?);
    }
    Ok((sign_in.0.begin_at(http, shared.port, callback).await?, None))
}

const SIGN_IN: device_relay::Kind<'static> = device_relay::Kind::Offering("sign-in");

fn listening_device(shared: &Shared, owner: &str) -> ApiResult<String> {
    match shared.backend.devices.resolve(&crate::devices::of_owner(owner), SIGN_IN) {
        device_relay::Resolved::Device(device) => Ok(device),
        device_relay::Resolved::NoneConnected | device_relay::Resolved::Several(_) => {
            Err(ApiError::bad(here_only(shared.language())))
        }
    }
}

pub fn request_of(method: &str, path: &str, query: &Value, origin: &str, body: &str) -> Value {
    json!({
        "method": method.to_ascii_uppercase(),
        "path": path,
        "query": query,
        "origin": origin,
        "body": serde_json::from_str::<Value>(body).unwrap_or_else(|_| json!(body)),
    })
}

fn relayed_request(origin: &str, sent: &Value) -> Option<Value> {
    let url = url::Url::parse(sent["url"].as_str()?).ok()?;
    let query: serde_json::Map<String, Value> =
        url.query_pairs().map(|(name, value)| (name.into_owned(), json!(value))).collect();
    let method = sent["method"].as_str().unwrap_or("GET");
    Some(request_of(method, url.path(), &Value::Object(query), origin, sent["body"].as_str().unwrap_or_default()))
}

pub async fn relayed(shared: &Shared, id: &str, owner: &str, origin: &str, sent: &Value) -> (u16, Value, bool) {
    let belongs = shared.flows.get(id).is_some_and(|flow| {
        flow.owner == owner
            && matches!(&flow.stage, Stage::Waiting(Waiting::Redirect { sign_in, authorization })
                if sign_in.0.listens() && origin_of(&authorization.url).is_some_and(|opened| opened == origin))
    });
    let Some(request) = relayed_request(origin, sent).filter(|_| belongs) else {
        return (403, Value::Null, false);
    };
    answered(shared, id, &request).await
}

pub async fn answered(shared: &Shared, id: &str, request: &Value) -> (u16, Value, bool) {
    let Some(Flow { stage: Stage::Waiting(Waiting::Redirect { sign_in, authorization }), .. }) = shared.flows.get(id)
    else {
        return (410, Value::Null, false);
    };
    let http = shared.backend.connectors.http();
    match sign_in.0.answer(http, &authorization, request, jiff::Timestamp::now()).await {
        Ok(Answered { status, body, grant: Some(grant) }) => {
            shared.flows.set(id, Stage::Granted(grant));
            (status, body, true)
        }
        Ok(Answered { status, body, grant: None }) => (status, body, false),
        Err(error) => {
            shared.flows.set(id, Stage::Failed(error.message.clone()));
            (400, json!(error.message), true)
        }
    }
}

fn watched(shared: &Shared, owner: &str, flow: &str, url: &str, capture: &[String], rename: &[Value]) -> bool {
    if capture.is_empty() || url.is_empty() {
        return false;
    }
    let hub = &shared.backend.devices;
    let mut message = json!({ "type": "sign-in", "flow": flow, "url": url, "capture": capture });
    if !rename.is_empty() {
        message["rename"] = json!(rename);
    }
    match hub.resolve(&crate::devices::of_owner(owner), SIGN_IN) {
        device_relay::Resolved::Device(device) => hub.push(&device, &message),
        device_relay::Resolved::NoneConnected | device_relay::Resolved::Several(_) => false,
    }
}

fn device_answer(code: &DeviceCode) -> Value {
    let url = code.verification_uri_complete.clone().unwrap_or_else(|| code.verification_uri.clone());
    json!({
        "kind": "device", "url": url, "code": code.user_code, "expiresIn": code.expires_in, "interval": code.interval,
    })
}

fn with_flow(mut answer: Value, flow: &str) -> Value {
    answer["flow"] = json!(flow);
    answer
}

pub fn back_to(provider: &str, id: &str) -> String {
    format!("/settings/connections?connect={provider}&flow={id}")
}

pub fn refused(shared: &Shared, state: &str, told: &str) -> ApiResult<String> {
    let id = shared.flows.by_state(state).ok_or_else(|| ApiError::missing(expired()))?;
    let provider = shared.flows.get(&id).map(|flow| flow.provider).unwrap_or_default();
    let message = if told.is_empty() { refused_text(shared.language()) } else { told.to_owned() };
    shared.flows.set(&id, Stage::Failed(message));
    Ok(back_to(&provider, &id))
}

pub async fn callback(shared: &Shared, state: &str, code: &str) -> ApiResult<String> {
    let id = shared.flows.by_state(state).ok_or_else(|| ApiError::missing(expired()))?;
    let Some(Flow { provider, stage: Stage::Waiting(Waiting::Redirect { sign_in, authorization }), .. }) =
        shared.flows.get(&id)
    else {
        return Err(ApiError::missing(expired()));
    };
    let http = shared.backend.connectors.http();
    let now = jiff::Timestamp::now();
    match sign_in.finish(http, &authorization, state, code, now).await {
        Ok(grant) => shared.flows.set(&id, Stage::Granted(grant)),
        Err(error) => shared.flows.set(&id, Stage::Failed(error.message)),
    }
    Ok(back_to(&provider, &id))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hop {
    Away(String),
    Back(String),
}

pub async fn proceeded(shared: &Shared, state: &str, query: &HashMap<String, String>) -> ApiResult<Hop> {
    let id = shared.flows.by_state(state).ok_or_else(|| ApiError::missing(expired()))?;
    let Some(Flow { provider, stage: Stage::Waiting(Waiting::Redirect { sign_in, authorization }), .. }) =
        shared.flows.get(&id)
    else {
        return Err(ApiError::missing(expired()));
    };
    let http = shared.backend.connectors.http();
    let given = serde_json::to_value(query).unwrap_or_default();
    match sign_in.proceed(http, &authorization, &given, jiff::Timestamp::now()).await {
        Ok(Proceeded::Redirect(next)) => {
            let url = next.url.clone();
            shared.flows.set(&id, Stage::Waiting(Waiting::Redirect { sign_in, authorization: next }));
            Ok(Hop::Away(url))
        }
        Ok(Proceeded::Granted(grant)) => {
            shared.flows.set(&id, Stage::Granted(grant));
            Ok(Hop::Back(back_to(&provider, &id)))
        }
        Err(error) => {
            shared.flows.set(&id, Stage::Failed(error.message));
            Ok(Hop::Back(back_to(&provider, &id)))
        }
    }
}

pub async fn poll(shared: &Shared, flow_id: &str, choice: Option<&str>) -> ApiResult<Value> {
    let Some(flow) = shared.flows.get(flow_id) else {
        let message = shared.language().pick(
            "The sign-in expired. Start again.",
            "El inicio de sesión expiró. Empieza de nuevo.",
            "A entrada expirou. Comece de novo.",
        );
        return Ok(json!({ "state": "failed", "message": message }));
    };
    let stage = match flow.stage.clone() {
        Stage::Waiting(waiting @ (Waiting::Device { .. } | Waiting::Steps { .. })) => {
            match device_poll(shared, with_capture(shared, flow_id, waiting)).await {
                Stage::Granted(grant) => accounts(shared, &flow, grant).await,
                other => other,
            }
        }
        Stage::Waiting(Waiting::Ai(ai)) => crate::ai::poll(shared, &ai),
        Stage::Granted(grant) => accounts(shared, &flow, grant).await,
        Stage::Choose { grant, options } => {
            match choice.and_then(|wanted| options.iter().find(|option| option.id == wanted)) {
                Some(chosen) => finish(shared, &flow, &grant, chosen).await,
                None => Stage::Choose { grant, options },
            }
        }
        other => other,
    };
    shared.flows.set(flow_id, stage.clone());
    Ok(shown(shared, &flow.provider, stage))
}

fn shown(shared: &Shared, provider: &str, stage: Stage) -> Value {
    match stage {
        Stage::Waiting(_) | Stage::Granted(_) => json!({ "state": "pending" }),
        Stage::Choose { options, .. } => {
            let language = shared.language();
            let choices: Vec<Value> = options
                .iter()
                .map(|option| json!({ "id": option.id, "label": option.label, "detail": detail(language, &option.settings) }))
                .collect();
            let key = ProviderKey::from(provider);
            let title = shared.backend.connectors.presentation(&key, language).map(|look| look.choose_title);
            let title = title
                .ok()
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| language.pick("Account", "Cuenta", "Conta").to_owned());
            json!({ "state": "choose", "title": title, "choices": choices })
        }
        Stage::Done(connection) => json!({ "state": "done", "connection": connection }),
        Stage::Failed(message) => json!({ "state": "failed", "message": message }),
    }
}

fn detail(language: domain::Language, settings: &Value) -> String {
    if let Some(told) = connectors::texts::detail(language, settings) {
        return told;
    }
    if let Some(told) = settings["detail"].as_str() {
        return told.to_owned();
    }
    let texts = settings.as_object().map(|fields| fields.values().filter_map(Value::as_str).collect::<Vec<_>>());
    texts.unwrap_or_default().join(" · ")
}

fn with_capture(shared: &Shared, flow_id: &str, waiting: Waiting) -> Waiting {
    match (waiting, shared.backend.devices.take_captured(flow_id)) {
        (Waiting::Steps { sign_in, mut started }, Some(found)) => {
            started.captured = found;
            Waiting::Steps { sign_in, started }
        }
        (waiting, _) => waiting,
    }
}

async fn device_poll(shared: &Shared, waiting: Waiting) -> Stage {
    let http = shared.backend.connectors.http();
    let now = jiff::Timestamp::now();
    let polled = match &waiting {
        Waiting::Device { app, code } => app.poll(http, &code.device_code, now).await,
        Waiting::Steps { sign_in, started } => sign_in.0.poll(http, started, now).await,
        Waiting::Redirect { .. } | Waiting::Ai(_) => Ok(Polled::Pending),
    };
    match polled {
        Ok(Polled::Pending | Polled::SlowDown { .. }) => Stage::Waiting(waiting),
        Ok(Polled::Expired) => Stage::Failed(
            shared
                .language()
                .pick(
                    "The code expired. Start again.",
                    "El código expiró. Empieza de nuevo.",
                    "O código expirou. Comece de novo.",
                )
                .to_owned(),
        ),
        Ok(Polled::Denied) => Stage::Failed(refused_text(shared.language())),
        Ok(Polled::Authorized(grant)) => Stage::Granted(grant),
        Err(error) => Stage::Failed(error.message),
    }
}

fn connection(id: &str, descriptor: &ProviderDescriptor) -> Connection {
    Connection {
        id: ConnectionId::from(id),
        provider: descriptor.key.clone(),
        label: descriptor.name.clone(),
        account: String::new(),
        capabilities: descriptor.capabilities.clone(),
    }
}

fn offered(shared: &Shared, provider: &str, method: Option<&str>) -> ApiResult<ProviderDescriptor> {
    let found = descriptor(shared, provider)?;
    Ok(shared.backend.connectors.offered(&found.key, method).unwrap_or(found))
}

async fn accounts(shared: &Shared, flow: &Flow, mut grant: Grant) -> Stage {
    let provider = flow.provider.as_str();
    let Ok(found) = offered(shared, provider, flow.method.as_deref()) else {
        return unknown_provider(shared.language());
    };
    grant.method.clone_from(&flow.method);
    let probe = format!("probe-{}", random_id().unwrap_or_default());
    let keeper = shared.backend.connectors.keeper();
    if let Err(error) = keeper.keep(&ConnectionId::from(probe.as_str()), &grant).await {
        return Stage::Failed(error.message);
    }
    let settings = entered(&flow.fields);
    let listed = shared.backend.connectors.accounts(&connection(&probe, &found), &settings).await;
    let _ = keeper.store().remove(&ConnectionId::from(probe.as_str())).await;
    let chooses = shared.backend.connectors.chooses(&found.key);
    match listed {
        Ok(options) if options.len() > 1 => Stage::Choose { grant, options },
        Ok(options) if options.is_empty() && !chooses.is_empty() => {
            Stage::Failed(nothing_to_choose(&found, shared.language()))
        }
        Ok(options) => {
            let fallback = AccountOption { id: String::new(), label: found.name.clone(), settings: json!({}) };
            finish(shared, flow, &grant, options.first().unwrap_or(&fallback)).await
        }
        Err(error) => Stage::Failed(shared.backend.connectors.told(&found.key, shared.language(), &error.message)),
    }
}

fn entered(fields: &Value) -> Value {
    let texts = fields.as_object().into_iter().flatten().filter_map(|(name, value)| {
        let text = value.as_str().map(str::trim).filter(|text| !text.is_empty())?;
        Some((name.clone(), json!(text)))
    });
    Value::Object(texts.collect())
}

fn nothing_to_choose(found: &ProviderDescriptor, language: Language) -> String {
    let name = &found.name;
    language.pick(
        format!("The {name} account has nothing to choose. Check the account's access and connect again."),
        format!("La cuenta de {name} no tiene nada para elegir. Revisa el acceso de la cuenta y conecta de nuevo."),
        format!("A conta do {name} não tem nada para escolher. Confira o acesso da conta e conecte de novo."),
    )
}

fn connection_id(shared: &Shared, flow: &Flow, label: &str) -> Option<String> {
    let store = &shared.backend.store;
    if let Some(id) = &flow.connection {
        return store.connection(id).ok().flatten().map(|record| record.id);
    }
    let records = store.connections_of(&flow.holder).unwrap_or_default();
    let same = records.iter().find(|record| record.provider == flow.provider && record.account.as_deref() == Some(label));
    Some(same.map_or_else(|| format!("c-{}", random_id().unwrap_or_default()), |record| record.id.clone()))
}

async fn finish(shared: &Shared, flow: &Flow, grant: &Grant, chosen: &AccountOption) -> Stage {
    let provider = flow.provider.as_str();
    let Ok(found) = offered(shared, provider, grant.method.as_deref().or(flow.method.as_deref())) else {
        return unknown_provider(shared.language());
    };
    let Some(id) = connection_id(shared, flow, &chosen.label) else {
        return Stage::Failed(crate::connections::no_such_connection().in_language(shared.language()));
    };
    let record = ConnectionRecord {
        id: id.clone(),
        provider: provider.to_owned(),
        label: chosen.label.clone(),
        account: Some(chosen.label.clone()),
        capabilities: found.capabilities.iter().map(|capability: &Capability| capability.0.clone()).collect(),
        settings: chosen.settings.clone(),
    };
    if let Err(error) = shared.backend.connectors.keeper().keep(&ConnectionId::from(id.as_str()), grant).await {
        return Stage::Failed(error.message);
    }
    if let Err(error) = shared.backend.store.save_connection(&record) {
        return Stage::Failed(error.to_string());
    }
    if let Err(error) = shared.backend.store.set_owner(store::ownership::CONNECTION, &id, &flow.holder) {
        return Stage::Failed(error.to_string());
    }
    if let Some(health) = shared.backend.orchestrator.health() {
        health.reconnected(&ConnectionId::from(id.as_str()));
    }
    crate::connections::announce(shared);
    Stage::Done(crate::connections::record_json(shared, &record, "ok", &flow.owner))
}
