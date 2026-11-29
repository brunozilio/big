use std::path::{Path, PathBuf};
use std::sync::Arc;

use domain::devices::DeviceRelay;
use domain::mcp::LocalMcp;
use serde_json::{Value, json};

use super::script_server::{Extra, ScriptAccess, ScriptServer};

pub type ModelAsk = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

const FOLDER: &str = "devices/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub kind: String,
    pub path: String,
}

pub fn declared() -> Vec<Declared> {
    let mut found: Vec<Declared> = content::builtin_files(FOLDER)
        .into_iter()
        .filter_map(|(path, _)| {
            let file = path.strip_prefix(FOLDER)?;
            let kind = file.strip_suffix(".ts").or_else(|| file.strip_suffix(".js"))?;
            let plain = !kind.is_empty() && !kind.contains('/') && !kind.contains('.');
            plain.then(|| Declared { kind: kind.to_owned(), path: path.to_owned() })
        })
        .collect();
    found.sort_by(|a, b| a.kind.cmp(&b.kind));
    found.dedup_by(|a, b| a.kind == b.kind);
    found
}

#[derive(Clone)]
pub struct Reach {
    pub session: String,
    pub roots: Vec<PathBuf>,
    pub cwd: PathBuf,
    pub ask: Option<ModelAsk>,
}

pub fn server(relay: &Arc<dyn DeviceRelay>, device: &Declared, reach: &Reach) -> Option<LocalMcp> {
    let name = domain::devices::server_name(&device.kind);
    let file = format!("{}{}", crate::hooks::BUILTIN_SCRIPT, device.path);
    let opened = ScriptServer::open(&name, Path::new(&file), &reach.cwd, ScriptAccess::default());
    match opened {
        Ok(server) => {
            domain::devices::declare(&name);
            let extended = server.extended(hosted(Arc::clone(relay), &device.kind, reach.clone()));
            Some(LocalMcp::new(name, Arc::new(extended)))
        }
        Err(error) => {
            tracing::warn!(%error, kind = %device.kind, "a device declaration does not load; its tools are left out");
            None
        }
    }
}

fn text(arguments: &Value, key: &str) -> String {
    arguments.as_str().map_or_else(|| arguments[key].as_str().unwrap_or_default().to_owned(), str::to_owned)
}

fn hosted(relay: Arc<dyn DeviceRelay>, kind: &str, reach: Reach) -> Extra {
    let kind = kind.to_owned();
    Arc::new(move |function: &str, arguments: &Value| {
        let (session, roots) = (reach.session.as_str(), reach.roots.as_slice());
        let answer = match function {
            "device.call" => relay.call(session, &kind, arguments.clone()),
            "device.list" => Ok(Value::Array(relay.list(session, &kind))),
            "device.choose" => relay.choose(session, &kind, &text(arguments, "deviceId")),
            "device.pair" => relay.pair(session, &kind),
            "device.upload" => relay.upload(&paths(arguments), roots),
            "device.save" => relay.save(&text(arguments, "name"), &text(arguments, "base64")).map(Value::String),
            "device.sites" => Ok(json!(domain::devices::approved_sites())),
            "device.remember" => {
                relay.remember(&kind, arguments[0].as_str().unwrap_or_default(), arguments[1].clone());
                Ok(Value::Null)
            }
            "device.recall" => Ok(relay.recall(&kind, &text(arguments, "key"))),
            "llm" => asked(reach.ask.as_ref(), arguments),
            _ => return None,
        };
        Some(answer)
    })
}

fn paths(arguments: &Value) -> Vec<String> {
    let listed = arguments.as_array().or_else(|| arguments["paths"].as_array());
    listed.into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn asked(ask: Option<&ModelAsk>, arguments: &Value) -> Result<Value, String> {
    let ask = ask.ok_or("no model is available to this device's tools")?;
    let system = arguments["system"].as_str().unwrap_or_default();
    let prompt = arguments["prompt"].as_str().unwrap_or_default();
    ask(system, prompt).map(Value::String).ok_or_else(|| "the model did not answer".to_owned())
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reach").field("session", &self.session).field("asks_a_model", &self.ask.is_some()).finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "devices_tests.rs"]
mod tests;
