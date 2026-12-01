use std::sync::Arc;

use async_trait::async_trait;
use objects::{Asked, Failure, Page, Request};
use serde_json::{Map, Value, json};

use super::bridge::{Answers, Script, invoke};
use super::host::{Local, Online};
use super::sessions::McpSessions;
use crate::error::ActionError;
use crate::http::Http;
use crate::memory::{ConnectorMemory, MemoryValues};
use crate::provider::ObjectSource;

pub const DESCRIBE: &str = "objects";
pub const LISTED: &str = "objectsListed";
pub const FAILED: &str = "objectsFailed";
pub const ENVIRONMENT: &str = "objectsEnvironment";

#[derive(Debug, Default)]
struct InProcess(MemoryValues);

impl Answers for InProcess {
    fn now(&self, function: &str, arguments: &Value) -> Option<Result<Value, String>> {
        let name = arguments["name"].as_str().unwrap_or_default();
        match function {
            "memory.get" => Some(self.0.get("", name)),
            "memory.set" => Some(self.0.set("", name, &arguments["value"]).map(|()| Value::Null)),
            "memory.swap" => {
                Some(self.0.swap("", name, &arguments["seen"], &arguments["value"]).map(Value::Bool))
            }
            _ => Local.now(function, arguments),
        }
    }
}

#[derive(Debug)]
pub struct ScriptedObjects {
    memory: Arc<InProcess>,
    script: Script,
    sessions: Arc<McpSessions>,
    reads_failures: bool,
}

pub(super) fn environment(script: &Script, export: &str) -> Result<Value, ActionError> {
    if script.kind(export) != "function" {
        return Ok(json!({}));
    }
    let names = script.invoke_here(export, &json!({}), Arc::new(Local))?;
    let names: Vec<String> = serde_json::from_value(names).map_err(ActionError::decode)?;
    let found: Map<String, Value> = names
        .into_iter()
        .filter_map(|name| platform::environment::var(&name).map(|value| (name, Value::String(value))))
        .collect();
    Ok(Value::Object(found))
}

impl ScriptedObjects {
    pub fn of(script: &Script, sessions: &Arc<McpSessions>) -> Option<ScriptedObjects> {
        (script.kind(DESCRIBE) == "function").then(|| ScriptedObjects {
            memory: Arc::default(),
            script: script.clone(),
            sessions: Arc::clone(sessions),
            reads_failures: script.kind(FAILED) == "function",
        })
    }

    fn said(&self, asked: &Asked, status: u16, body: &str) -> Option<Failure> {
        let input = json!({ "operation": asked.operation, "status": status, "body": body });
        let answer = self.script.invoke_here(FAILED, &input, Arc::new(Local));
        match answer {
            Ok(answer) => {
                let message = answer["message"].as_str().unwrap_or(body).to_owned();
                Failure::named(answer["kind"].as_str().unwrap_or_default(), message)
            }
            Err(error) => {
                tracing::warn!(error = %error.message, "the connector could not read a refusal of the storage");
                None
            }
        }
    }
}

#[async_trait]
impl ObjectSource for ScriptedObjects {
    async fn request(&self, http: &dyn Http, asked: &Asked) -> Result<Request, ActionError> {
        let mut input = serde_json::to_value(asked).map_err(ActionError::decode)?;
        input["environment"] = environment(&self.script, ENVIRONMENT)?;
        let online = Online::pooled(&self.script, http, Arc::clone(&self.sessions), &input)?;
        let answers = Arc::clone(&self.memory) as Arc<dyn Answers>;
        let value = invoke(&self.script, answers, &online, DESCRIBE, input).await?;
        serde_json::from_value(value).map_err(ActionError::decode)
    }

    fn listed(&self, asked: &Asked, body: &str) -> Result<Page, ActionError> {
        let input = json!({ "place": asked.place, "key": asked.key, "body": body });
        let value = self.script.invoke_here(LISTED, &input, Arc::new(Local))?;
        serde_json::from_value(value).map_err(ActionError::decode)
    }

    fn failed(&self, asked: &Asked, status: u16, body: &str) -> Failure {
        let said = if self.reads_failures { self.said(asked, status, body) } else { None };
        said.unwrap_or_else(|| Failure::of_status(status, &body.chars().take(500).collect::<String>()))
    }
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod tests;
