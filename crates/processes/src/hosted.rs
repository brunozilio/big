use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::install::{Installs, Listed, Status, Step, Wanted};
use super::pool::{Found, Pool};
use super::saved;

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

pub const INSTALL_CALLS: [&str; 10] =
    ["folder", "private", "list", "status", "run", "remove", "save", "saved", "discard", "keys"];

pub fn listed_processes(pool: &Pool, prefixes: &[&str]) -> Value {
    let found = prefixes.iter().flat_map(|prefix| pool.list_under(prefix).into_iter().map(|found| process_shown(&found, prefix)));
    Value::Array(found.collect())
}

fn process_shown(found: &Found, prefix: &str) -> Value {
    json!({
        "key": found.key.strip_prefix(prefix).unwrap_or(&found.key),
        "state": found.status.name(),
        "busy": found.used.is_some_and(|used| used.busy),
        "unusedMs": found.used.map(|used| u64::try_from(used.unused.as_millis()).unwrap_or(u64::MAX)),
        "port": found.used.and_then(|used| used.port),
    })
}

#[derive(Debug, Clone, Copy)]
pub struct Stopping<'a> {
    pub keys: &'a [&'a str],
    pub most: Duration,
    pub stop: &'a AtomicBool,
}

pub fn stop_call(pool: &Pool, arguments: &Value, stopping: &Stopping<'_>) -> Value {
    let given = |name: &str| arguments.get(name).and_then(Value::as_u64).map(Duration::from_millis);
    let Some(unused) = given("unusedMs") else {
        stopping.keys.iter().for_each(|key| pool.stop(key));
        return json!(true);
    };
    let wait = given("waitMs").unwrap_or_default().min(stopping.most);
    let deadline = std::time::Instant::now() + wait;
    let left = || deadline.saturating_duration_since(std::time::Instant::now());
    json!(stopping.keys.iter().all(|key| pool.stop_unused(key, unused, left(), stopping.stop)))
}

fn saved_call(installs: &Installs, call: &str, arguments: &Value, plugin: &str) -> Result<Value, String> {
    let (keeper, plugin) = installs.keeper(plugin)?;
    if call == "keys" {
        return keeper.keys(&plugin).map(|keys| json!(keys));
    }
    let key = saved::checked(text(arguments, "key")?)?;
    let seen = arguments.get("revision").and_then(Value::as_str);
    match call {
        "saved" => Ok(keeper.saved(&plugin, key)?.map_or(Value::Null, |saved| json!(saved))),
        "discard" => keeper.discard(&plugin, key, seen).map(|()| Value::Null),
        _ => {
            let given = text(arguments, "text")?;
            if given.len() > saved::MOST_BYTES {
                return Err(format!("a saved text has at most {} bytes", saved::MOST_BYTES));
            }
            let secret = arguments.get("secret").and_then(Value::as_bool).unwrap_or(false);
            let revision = keeper.save(&plugin, key, &saved::Saving { text: given, secret, seen })?;
            Ok(json!({ "revision": revision }))
        }
    }
}

pub fn install_call(installs: &Installs, call: &str, arguments: &Value, asked: &Asked<'_>) -> Result<Value, String> {
    if !INSTALL_CALLS.contains(&call) {
        return Err(format!("ctx.install.{call} is not a function"));
    }
    let plugin = asked.plugin;
    let wanted = || -> Result<Wanted<'_>, String> {
        Ok(Wanted { plugin, name: text(arguments, "name")?, program: text(arguments, "program")? })
    };
    match call {
        "folder" => Ok(json!(installs.folder(plugin)?)),
        "private" => Ok(json!(installs.private(plugin, text(arguments, "name")?)?)),
        "save" | "saved" | "discard" | "keys" => saved_call(installs, call, arguments, plugin),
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
