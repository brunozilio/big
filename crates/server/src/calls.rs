use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use serde_json::{Value, json};
use store::ConnectionRecord;

use crate::attachments::random_id;
use crate::error::{ApiError, ApiResult, said};
use crate::state::Shared;

pub(crate) fn connection(record: &ConnectionRecord) -> Connection {
    Connection {
        id: ConnectionId::from(record.id.as_str()),
        provider: ProviderKey::from(record.provider.as_str()),
        label: record.label.clone(),
        account: record.account.clone().unwrap_or_default(),
        capabilities: record.capabilities.iter().map(|name| Capability::from(name.as_str())).collect(),
    }
}

struct Caller<'a> {
    shared: &'a Shared,
    record: &'a ConnectionRecord,
}

impl Caller<'_> {
    async fn call(&self, action: &str, args: Value) -> ApiResult<Value> {
        let key = format!("{}:{}", brand::connectors::MARKER.get(), random_id()?);
        let hub = &self.shared.backend.connectors;
        Ok(hub.call(&connection(self.record), &self.record.settings, action, &args, &key).await?)
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn arg<'a>(args: &'a Value, name: &str) -> ApiResult<&'a str> {
    args[name].as_str().filter(|text| !text.is_empty()).ok_or_else(|| {
        ApiError::bad(said(format!("{name} is missing."), format!("Falta {name}."), format!("Falta {name}.")))
    })
}

fn unknown(action: &str) -> ApiError {
    ApiError::bad(said(
        format!("The action {action} does not exist for the page."),
        format!("La acción {action} no existe para la página."),
        format!("A ação {action} não existe para a página."),
    ))
}

pub async fn run(shared: &Shared, record: &ConnectionRecord, action: &str, args: &Value) -> ApiResult<Value> {
    let caller = Caller { shared, record };
    match action {
        PICK => pick(&caller, args).await,
        action if is_options(action) => options(&caller, action, args).await,
        action => declared(&caller, action, args).await,
    }
}

const PICK: &str = "pick";

async fn declared(caller: &Caller<'_>, action: &str, args: &Value) -> ApiResult<Value> {
    let connectors = &caller.shared.backend.connectors;
    let descriptor = connectors.descriptor(&ProviderKey::from(caller.record.provider.as_str()))?;
    let open = descriptor.actions.iter().any(|spec| spec.name == action && !spec.secret);
    if !open || connectors::contracts::is_host_secret(action) {
        return Err(unknown(action));
    }
    caller.call(action, args.clone()).await
}

async fn pick(caller: &Caller<'_>, args: &Value) -> ApiResult<Value> {
    let key = arg(args, "pick")?;
    let connectors = &caller.shared.backend.connectors;
    let provider = ProviderKey::from(caller.record.provider.as_str());
    let look = connectors.presentation(&provider, caller.shared.language())?;
    let missing = || {
        ApiError::bad(said(
            format!("The option {key} does not exist for this connection."),
            format!("La opción {key} no existe para esta conexión."),
            format!("A opção {key} não existe para esta conexão."),
        ))
    };
    let spec = connectors::picks::find(&look, &caller.record.capabilities, key).ok_or_else(missing)?;
    let descriptor = connectors.descriptor(&provider)?;
    let reads = descriptor.actions.iter().any(|action| action.name == spec.action && !action.writes && !action.secret);
    if !reads {
        return Err(missing());
    }
    let query = args["query"].as_str().unwrap_or_default();
    let bound = args["bound"].as_str().unwrap_or_default();
    let found = caller.call(&spec.action, spec.args(query, bound)).await?;
    Ok(json!(spec.rows(&found, query)))
}

fn is_options(action: &str) -> bool {
    action
        .split_once('.')
        .is_some_and(|(capability, name)| !capability.is_empty() && name == connectors::contracts::OPTIONS)
}

async fn options(caller: &Caller<'_>, action: &str, args: &Value) -> ApiResult<Value> {
    let mut wanted = json!({});
    for name in ["query", "field"] {
        if let Some(value) = args[name].as_str().filter(|value| !value.is_empty()) {
            wanted[name] = json!(value);
        }
    }
    let chosen = chosen_of(&args["chosen"]);
    if !chosen.is_empty() {
        wanted["chosen"] = Value::Object(chosen);
    }
    let names = names_of(&args["names"]);
    if !names.is_empty() {
        wanted["names"] = json!(names);
    }
    if let Some(page) = args["page"].as_u64().filter(|page| *page > 0) {
        wanted["page"] = json!(page);
    }
    let found = caller.call(action, wanted).await?;
    let listed: Vec<Value> = items(&found)
        .iter()
        .map(|option| {
            let value = text(&option["value"]);
            let label = Some(text(&option["label"])).filter(|label| !label.is_empty()).unwrap_or_else(|| value.clone());
            json!({ "value": value, "label": label, "detail": option["detail"].as_str() })
        })
        .filter(|option| !text(&option["value"]).is_empty())
        .collect();
    Ok(json!(listed))
}

const MOST_NAMES: usize = 8;

fn names_of(given: &Value) -> Vec<String> {
    let listed = items(given).iter().filter_map(Value::as_str).map(str::trim).filter(|name| !name.is_empty());
    let mut names: Vec<String> = Vec::new();
    for name in listed {
        if names.len() < MOST_NAMES && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

fn chosen_of(given: &Value) -> serde_json::Map<String, Value> {
    let pairs = given.as_object().into_iter().flatten();
    pairs
        .filter_map(|(name, value)| {
            let text = value.as_str().map(str::trim).filter(|text| !text.is_empty())?;
            Some((name.clone(), json!(text)))
        })
        .collect()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
