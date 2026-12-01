use connectors::picks::PickSpec;
use serde_json::{Map, Value, json};
use store::{Application, ConnectionRecord, Repository};

use crate::calls::connection;
use crate::error::{ApiError, ApiResult, said};
use crate::marks::serving;
use crate::state::Shared;

pub const SUBJECT: &str = "{subject}";

pub struct Resolved {
    pub connection: String,
    pub subject: Option<String>,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub repo: Option<String>,
    pub heads: Map<String, Value>,
}

fn filled(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_owned),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub fn resolver(shared: &Shared, kind: &str) -> Option<PickSpec> {
    let connectors = &shared.backend.connectors;
    let defaults = connectors::picks::defaults();
    connectors.descriptors().into_iter().find_map(|descriptor| {
        let look = connectors.presentation(&descriptor.key, shared.language()).unwrap_or_default();
        let capabilities: Vec<String> = descriptor.capabilities.iter().map(|found| found.as_str().to_owned()).collect();
        let declared = connectors::picks::declared(&look, &capabilities, &defaults);
        declared.into_iter().find(|spec| spec.source() == Some(kind) && spec.becomes["resolve"].is_object())
    })
}

fn bound<'a>(application: Option<&'a Application>, capability: &str) -> Option<&'a str> {
    let application = application?;
    let repositories = application.repositories.iter().filter_map(|repository| repository.bound(capability));
    let binding = repositories.chain(application.bound(capability)).next()?;
    Some(binding.connection.as_str())
}

pub fn record_for(
    shared: &Shared,
    owner: &str,
    (source, application): (&Value, Option<&Application>),
    capability: &str,
) -> ApiResult<ConnectionRecord> {
    let connections = shared.backend.store.connections_of(owner)?;
    let chosen = filled(&source["connection"]).or_else(|| bound(application, capability).map(str::to_owned));
    let found = match &chosen {
        Some(id) => connections.iter().find(|record| &record.id == id),
        None => serving(&connections, capability),
    };
    found.cloned().ok_or_else(|| {
        ApiError::bad(said(
            format!("Connect an account for {capability} to start from this source."),
            format!("Conecta una cuenta de {capability} para empezar desde este origen."),
            format!("Conecte uma conta de {capability} para começar desta origem."),
        ))
    })
}

fn args_of(declared: &Value, subject: &str) -> Value {
    match declared {
        Value::String(text) => json!(text.replace(SUBJECT, subject)),
        Value::Object(fields) => {
            Value::Object(fields.iter().map(|(name, value)| (name.clone(), args_of(value, subject))).collect())
        }
        other => other.clone(),
    }
}

fn at(found: &Value, path: &str) -> Value {
    path.split('.').fold(found, |value, name| &value[name]).clone()
}

pub async fn read(shared: &Shared, spec: &PickSpec, record: &ConnectionRecord, subject: &str) -> ApiResult<Value> {
    let declared = &spec.becomes["resolve"];
    let action = declared["action"].as_str().unwrap_or_default();
    let args = args_of(&declared["args"], subject);
    let hub = &shared.backend.connectors;
    hub.call(&connection(record), &record.settings, action, &args, "").await.map_err(|error| {
        ApiError::bad(said(
            format!("Could not read {subject}: {}", error.shown()),
            format!("No pude leer {subject}: {}", error.shown()),
            format!("Não consegui ler {subject}: {}", error.shown()),
        ))
    })
}

pub async fn resolve(
    shared: &Shared,
    owner: &str,
    spec: &PickSpec,
    (source, application): (&Value, Option<&Application>),
) -> ApiResult<Option<Resolved>> {
    let declared = &spec.becomes["resolve"];
    let subject = filled(&source["subject"]).unwrap_or_default();
    let record = record_for(shared, owner, (source, application), &spec.capability)?;
    let found = match read(shared, spec, &record, &subject).await {
        Ok(found) => found,
        Err(_) if declared["optional"] == true => return Ok(None),
        Err(error) => return Err(error),
    };
    let fields = &declared["fields"];
    let pick = |name: &str| fields[name].as_str().and_then(|path| filled(&at(&found, path)));
    let mut heads = Map::new();
    for name in ["head", "base"] {
        if let Some(branch) = pick(name) {
            heads.insert(name.to_owned(), json!(branch));
        }
    }
    if fields["repo"].is_string() && pick("repo").is_none() {
        return Err(ApiError::bad(said(
            format!("{subject} does not say which repository it is from."),
            format!("{subject} no dice de qué repositorio es."),
            format!("{subject} não diz de qual repositório é."),
        )));
    }
    let resolved = Resolved {
        connection: record.id,
        subject: pick("subject"),
        title: pick("title"),
        kind: pick("type"),
        repo: pick("repo"),
        heads,
    };
    Ok(Some(resolved))
}

pub fn matching<'a>(applications: &'a [Application], repo: &str) -> Option<(&'a Application, &'a Repository)> {
    applications.iter().find_map(|application| {
        let holds = |repository: &&Repository| {
            repository.bindings.values().any(|binding| binding.is_set() && binding.holds(repo))
        };
        application.repositories.iter().find(holds).map(|repository| (application, repository))
    })
}
