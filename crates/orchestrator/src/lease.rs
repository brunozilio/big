use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use connectors::contracts;
use domain::effect::{Call, ErrorClass};
use serde_json::{Map, Value, json};
use store::Binding;

use crate::agent::Failure;
use crate::effects::Who;
use crate::protocol::Command;
use crate::reading::connector;
use crate::shared::Shared;

pub const FETCH_COMMAND: &str = "lease";
pub const CALLBACK_PATH: &str = "/api/leases/";

const MOST_FILES: usize = 16;
const MOST_FILE_BYTES: usize = 1024 * 1024;
const MOST_VARIABLES: usize = 64;
const PLAIN: &str = "text/plain; charset=utf-8";

const STEP: domain::origin::Attribution =
    domain::origin::Attribution { item: None, step: None, origin: domain::origin::Origin::Step };

#[derive(Debug, Default)]
pub struct Leases(Mutex<HashMap<String, (String, Call)>>);

impl Leases {
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, Call)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn call(&self, token: &str) -> Option<(String, Call)> {
        self.held().get(token).cloned()
    }
}

#[derive(Debug)]
pub struct Lease {
    shared: Arc<Shared>,
    token: String,
    folder: PathBuf,
    pub environment: Vec<(String, String)>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.shared.leases.held().remove(&self.token);
        if self.folder.exists()
            && let Err(error) = std::fs::remove_dir_all(&self.folder)
        {
            tracing::debug!(%error, "the lease folder could not be removed");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub body: String,
    pub kind: String,
}

#[derive(Debug, PartialEq, Eq)]
struct Asked {
    capability: String,
    connection: Option<String>,
    environment: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Declared {
    variables: Vec<(String, String)>,
    files: Vec<(String, String)>,
    callback: bool,
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
}

fn asked(lease: &Value) -> Option<Asked> {
    match lease {
        Value::String(_) => Some(Asked { capability: text(lease)?, connection: None, environment: None }),
        Value::Object(fields) => Some(Asked {
            capability: fields.get("capability").and_then(text)?,
            connection: fields.get("connection").and_then(text),
            environment: fields.get("environment").and_then(text),
        }),
        _ => None,
    }
}

fn bound_args(chosen: &Binding, environment: Option<&str>) -> Value {
    let mut args = json!({});
    if !chosen.value.is_empty() {
        args["binding"] = json!(chosen.value);
    }
    if !chosen.profiles.is_empty() {
        args["profiles"] = json!(chosen.profiles);
    }
    if let Some(environment) = environment {
        args["environment"] = json!(environment);
    }
    args
}

fn wanted(asked: &Asked, chosen: Option<&Binding>) -> (Call, bool) {
    let optional = asked.connection.is_none();
    let chosen = chosen.filter(|chosen| asked.connection.as_ref().is_none_or(|id| id == &chosen.connection));
    let environment = asked.environment.as_deref();
    let args = match chosen {
        Some(chosen) => bound_args(chosen, environment),
        None => environment.map_or_else(|| json!({}), |environment| json!({ "environment": environment })),
    };
    let connection = asked.connection.clone().or_else(|| chosen.map(|chosen| chosen.connection.clone()));
    let call = Call {
        capability: asked.capability.clone(),
        action: contracts::lease_of(&asked.capability),
        connection,
        args,
        operation: None,
    };
    (call, optional)
}

fn chosen(shared: &Shared, input: &Value, capability: &str) -> Option<Binding> {
    let id = crate::application::id_of(input)?;
    let application = shared.store.application(&id).ok().flatten()?;
    application.bound(capability).cloned()
}

fn token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn callback_of(url: &str) -> Result<Value, Failure> {
    let program = std::env::current_exe().map_err(|error| Failure::permanent(error.to_string()))?;
    let command = format!("{} {FETCH_COMMAND} {url}", quoted(&program.to_string_lossy()));
    Ok(json!({ "url": url, "command": command }))
}

fn loopback(base: &str) -> bool {
    let Some(rest) = base.strip_prefix("http://") else { return false };
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(inside) => inside.split(']').next().unwrap_or_default(),
        None => authority.rsplit_once(':').map_or(authority, |(host, _)| host),
    };
    host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|next| next == '_' || next.is_ascii_alphanumeric())
}

fn file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 64
        && name.chars().all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

fn strings(given: &Value, what: &str, most: usize, valid: fn(&str) -> bool) -> Result<Vec<(String, String)>, String> {
    let empty = Map::new();
    let fields = match given {
        Value::Null => &empty,
        Value::Object(fields) => fields,
        _ => return Err(format!("the lease {what} are not an object")),
    };
    if fields.len() > most {
        return Err(format!("the lease declares more than {most} {what}"));
    }
    fields
        .iter()
        .map(|(name, value)| match value.as_str() {
            Some(text) if valid(name) => Ok((name.clone(), text.to_owned())),
            Some(_) => Err(format!("the lease {what} name {name} is not allowed")),
            None => Err(format!("the lease {what} {name} is not text")),
        })
        .collect()
}

fn declared(opened: &Value) -> Result<Declared, String> {
    let variables = strings(&opened["env"], "variables", MOST_VARIABLES, variable_name)?;
    let files = strings(&opened["files"], "files", MOST_FILES, file_name)?;
    if let Some((name, _)) = files.iter().find(|(_, content)| content.len() > MOST_FILE_BYTES) {
        return Err(format!("the lease file {name} is larger than {MOST_FILE_BYTES} bytes"));
    }
    Ok(Declared { variables, files, callback: opened["callback"].as_bool().unwrap_or(false) })
}

fn placed(value: &str, folder: &Path, files: &[(String, String)]) -> String {
    files.iter().fold(value.to_owned(), |value, (name, _)| {
        value.replace(&format!("{{file:{name}}}"), &folder.join(name).to_string_lossy())
    })
}

fn materialize(folder: &Path, declared: &Declared) -> std::io::Result<Vec<(String, String)>> {
    if !declared.files.is_empty() {
        std::fs::create_dir_all(folder)?;
        platform::make_private_dir(folder)?;
    }
    for (name, content) in &declared.files {
        platform::private_file::write(&folder.join(name), content.as_bytes())?;
    }
    let placed = |(name, value): &(String, String)| (name.clone(), placed(value, folder, &declared.files));
    Ok(declared.variables.iter().map(placed).collect())
}

fn kept(error: impl std::fmt::Display) -> Failure {
    Failure::Class(ErrorClass::Transient, format!("the lease could not be kept: {error}"))
}

fn callback_url(shared: &Shared, token: &str) -> Result<String, Failure> {
    let base = shared.config.server.clone().ok_or_else(|| Failure::permanent("the server address is not known"))?;
    if !loopback(&base) {
        return Err(Failure::permanent("the lease callback only answers on this computer"));
    }
    Ok(format!("{}{CALLBACK_PATH}{token}", base.trim_end_matches('/')))
}

pub async fn lease(shared: &Arc<Shared>, command: &Command, input: &Value) -> Result<Option<Lease>, Failure> {
    let Some(asked) = asked(&command.args["lease"]) else { return Ok(None) };
    let (call, optional) = wanted(&asked, chosen(shared, input, &asked.capability).as_ref());
    let owner = domain::principal::owner_in(input).to_owned();
    let (connection, _) = match crate::effects::connection_of(shared, &owner, input, &call) {
        Ok(found) => found,
        Err(Failure::Blocked(_)) if optional => return Ok(None),
        Err(failure) => return Err(failure),
    };
    let call = Call { connection: Some(connection.id.to_string()), ..call };
    let token = token();
    let mut args = call.args.clone();
    args["callback"] = callback_of(&callback_url(shared, &token)?)?;
    let opening = Call { args, ..call.clone() };
    let who = Who { owner: &owner, language: crate::agent::language_of(shared, input), charged: &STEP, space: input };
    let opened = connector(shared, who, &opening, &format!("{}:{FETCH_COMMAND}:{token}", brand::COMMAND)).await?;
    let declared = declared(&opened).map_err(Failure::permanent)?;
    let folder = shared.config.data.join("leases").join(&token);
    let mut lease = Lease { shared: Arc::clone(shared), token: token.clone(), folder, environment: Vec::new() };
    if declared.callback {
        let answering = Call { action: contracts::callback_of(&asked.capability), ..opening };
        shared.leases.held().insert(token, (owner, answering));
    }
    lease.environment = materialize(&lease.folder, &declared).map_err(kept)?;
    Ok(Some(lease))
}

fn answer_of(answered: &Value) -> Result<Answer, String> {
    let body = answered["body"].as_str().ok_or("the lease callback gave no body")?.to_owned();
    let given = answered["type"].as_str().map(str::trim).filter(|kind| !kind.is_empty());
    let safe = given.filter(|kind| kind.len() <= 100 && kind.chars().all(|next| next.is_ascii_graphic() || next == ' '));
    Ok(Answer { body, kind: safe.unwrap_or(PLAIN).to_owned() })
}

pub async fn callback(shared: &Shared, token: &str) -> crate::error::Result<Answer> {
    let (owner, call) = shared.leases.call(token).ok_or(crate::error::Error::UnknownLeaseToken)?;
    let key = format!("{}:{FETCH_COMMAND}:{}", brand::COMMAND, uuid::Uuid::new_v4().simple());
    let language = shared.store.language().unwrap_or_default();
    let who = Who { owner: &owner, language, charged: &STEP, space: &Value::Null };
    match connector(shared, who, &call, &key).await {
        Ok(answered) => answer_of(&answered).map_err(crate::error::Error::Lease),
        Err(Failure::Class(_, message) | Failure::Blocked(message)) => Err(crate::error::Error::Lease(message)),
    }
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;
