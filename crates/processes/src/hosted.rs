use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::install::{Installs, Listed, Status, Step, Wanted};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Install,
    Remove,
}

pub struct Asked<'a> {
    pub plugin: &'a str,
    pub consent: &'a dyn Fn(Change, &str) -> bool,
    pub wait: Duration,
    pub stop: &'a AtomicBool,
}

impl std::fmt::Debug for Asked<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked").field("plugin", &self.plugin).field("wait", &self.wait).finish_non_exhaustive()
    }
}

fn text<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
    arguments.get(name).and_then(Value::as_str).ok_or_else(|| format!("`{name}` must be a text"))
}

pub fn which_asked(arguments: &Value) -> Value {
    let command = arguments.as_str().or_else(|| arguments.get("command").and_then(Value::as_str)).unwrap_or_default();
    super::process::which(command).map_or(Value::Null, |found| json!(found))
}

pub fn install_call(installs: &Installs, call: &str, arguments: &Value, asked: &Asked<'_>) -> Result<Value, String> {
    let plugin = asked.plugin;
    let wanted = || -> Result<Wanted<'_>, String> {
        Ok(Wanted { plugin, name: text(arguments, "name")?, program: text(arguments, "program")? })
    };
    match call {
        "folder" => Ok(json!(installs.folder(plugin)?)),
        "list" => Ok(Value::Array(installs.list(plugin)?.iter().map(listed).collect())),
        "status" => installs.status(&wanted()?).map(|status| shown(&status)),
        "remove" => {
            let name = text(arguments, "name")?;
            if !(asked.consent)(Change::Remove, name) {
                return Err(format!("removing {name} was not approved for this call"));
            }
            installs.remove(plugin, name).map(|()| Value::Null)
        }
        "run" => {
            let wanted = wanted()?;
            let steps: Vec<Step> = serde_json::from_value(arguments.get("steps").cloned().unwrap_or(Value::Null))
                .map_err(|error| format!("the install steps: {error}"))?;
            let wait = arguments.get("waitMs").and_then(Value::as_u64).map_or(asked.wait, Duration::from_millis);
            let allowed = (asked.consent)(Change::Install, wanted.name);
            let ran = installs.run(&wanted, steps, allowed, wait.min(asked.wait), asked.stop)?;
            Ok(shown(&ran))
        }
        other => Err(format!("ctx.install.{other} is not a function")),
    }
}

fn shown(status: &Status) -> Value {
    let mut shown = super::install::stated(&status.state);
    shown["program"] = json!(status.program.display().to_string());
    shown["received"] = json!(status.received);
    shown["total"] = json!(status.total);
    shown
}

fn listed(found: &Listed) -> Value {
    let mut shown = super::install::stated(&found.state);
    shown["name"] = json!(found.name);
    shown["received"] = json!(found.received);
    shown["total"] = json!(found.total);
    shown["files"] = found.files.iter().map(|(path, bytes)| json!({ "path": path, "bytes": bytes })).collect();
    shown
}
