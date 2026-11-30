use std::sync::Arc;
use std::time::Duration;

use processes::{Launch, Lease, Matching, Opened, Reply, RequestError};
use serde_json::{Value, json};

use super::{Reach, text};

pub const SPACE: &str = "process";

pub const CALLS: [&str; 14] = [
    "which", "start", "status", "stop", "list", "request", "notify", "waitFor", "kept", "forget", "state", "setState",
    "next", "output",
];

const START_WAIT: Duration = Duration::from_secs(60);
const ANSWER_WAIT: Duration = Duration::from_secs(60);

pub fn call(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    if !CALLS.contains(&name) {
        return Err(format!("ctx.{SPACE}.{name} is not a function"));
    }
    match name {
        "which" => Ok(processes::which_asked(arguments)),
        "start" => start(reach, arguments),
        "status" => Ok(json!(status(reach, arguments)?.name())),
        "stop" => stop(reach, arguments),
        "list" => {
            let (own, shared) = (own_prefix(reach)?, shared_prefix(reach)?);
            Ok(processes::listed_processes(pool(reach)?, &[&own, &shared]))
        }
        "request" => request(reach, arguments),
        other => with_process(reach, other, arguments),
    }
}

fn pool<'r>(reach: &'r Reach<'_>) -> Result<&'r Arc<processes::Pool>, String> {
    let session = reach.workspace.services.plugins.as_ref().ok_or("processes are not available here")?;
    Ok(&session.host.pool)
}

fn own_prefix(reach: &Reach<'_>) -> Result<String, String> {
    reach.fence.owner().prefix(&reach.workspace.session_id)
}

fn shared_prefix(reach: &Reach<'_>) -> Result<String, String> {
    reach.fence.owner().prefix("")
}

fn own_key(reach: &Reach<'_>, key: &str) -> Result<String, String> {
    Ok(format!("{}{key}", own_prefix(reach)?))
}

fn shared_key(reach: &Reach<'_>, key: &str) -> Result<String, String> {
    Ok(format!("{}{key}", shared_prefix(reach)?))
}

pub fn lease_port(reach: &Reach<'_>, port: u16) -> Option<Lease> {
    let pool = pool(reach).ok()?;
    let own = pool.lease_port_under(&own_prefix(reach).ok()?, port);
    own.or_else(|| pool.lease_port_under(&shared_prefix(reach).ok()?, port))
}

fn key_of(reach: &Reach<'_>, arguments: &Value) -> Result<String, String> {
    let key = text(arguments, "key")?;
    if key.is_empty() || key.contains('\u{0}') {
        return Err("a process key must be a plain text".into());
    }
    let shared = arguments.get("shared").and_then(Value::as_bool) == Some(true);
    if shared { shared_key(reach, key) } else { own_key(reach, key) }
}

fn found(reach: &Reach<'_>, arguments: &Value) -> Result<Option<Lease>, String> {
    let key = text(arguments, "key")?;
    let pool = pool(reach)?;
    let shared = shared_key(reach, key)?;
    Ok(pool.lease(&own_key(reach, key)?).or_else(|| pool.lease(&shared)))
}

fn running(reach: &Reach<'_>, arguments: &Value) -> Result<Lease, String> {
    let key = text(arguments, "key")?;
    found(reach, arguments)?.ok_or_else(|| format!("{key} is not running"))
}

fn wait(reach: &Reach<'_>, arguments: &Value, otherwise: Duration) -> Duration {
    let asked = arguments.get("waitMs").and_then(Value::as_u64).map_or(otherwise, Duration::from_millis);
    reach.bounded(asked)
}

fn start(reach: &Reach<'_>, arguments: &Value) -> Result<Value, String> {
    let launch = Launch::read(arguments)?;
    let workspace = reach.workspace;
    let cwd = workspace.resolve(&launch.cwd.display().to_string());
    if !cwd.is_dir() {
        return Err(format!("{} is not a folder", cwd.display()));
    }
    let launch = Launch { cwd, ..launch };
    let key = key_of(reach, arguments)?;
    let waited = wait(reach, arguments, START_WAIT);
    match pool(reach)?.open(&key, &launch, waited, &workspace.stop)? {
        Opened::Ready { process, started, opened } => {
            Ok(json!({ "state": "running", "started": started, "opened": opened, "port": process.port() }))
        }
        Opened::Starting => Ok(json!({ "state": "starting" })),
    }
}

fn status(reach: &Reach<'_>, arguments: &Value) -> Result<processes::Status, String> {
    let key = text(arguments, "key")?;
    let pool = pool(reach)?;
    let own = pool.status(&own_key(reach, key)?);
    let shared = shared_key(reach, key)?;
    Ok(if own == processes::Status::Absent { pool.status(&shared) } else { own })
}

fn stop(reach: &Reach<'_>, arguments: &Value) -> Result<Value, String> {
    let key = text(arguments, "key")?;
    let (own, shared) = (own_key(reach, key)?, shared_key(reach, key)?);
    let most = reach.bounded(START_WAIT);
    let stopping = processes::Stopping { keys: &[&own, &shared], most, stop: &reach.workspace.stop };
    Ok(processes::stop_call(pool(reach)?, arguments, &stopping))
}

fn request(reach: &Reach<'_>, arguments: &Value) -> Result<Value, String> {
    let method = text(arguments, "method")?;
    let Some(process) = found(reach, arguments)? else {
        return Ok(json!({ "failed": format!("{} is not running", text(arguments, "key")?), "busy": false }));
    };
    let params = arguments.get("params").cloned().unwrap_or(Value::Null);
    let waited = wait(reach, arguments, ANSWER_WAIT);
    Ok(match process.request(method, params, &reach.workspace.stop, waited) {
        Ok(Reply::Result(result)) => json!({ "result": result }),
        Ok(Reply::Error { code, message }) => json!({ "error": { "code": code, "message": message } }),
        Err(RequestError::Busy(text)) => json!({ "failed": text, "busy": true }),
        Err(RequestError::Failed(text)) => json!({ "failed": text, "busy": false }),
    })
}

fn matching(arguments: &Value) -> Matching {
    let pairs = |key: &str| arguments.get(key).and_then(Value::as_object).into_iter().flatten();
    Matching {
        equal: pairs("match").map(|(path, value)| (path.clone(), value.clone())).collect(),
        at_least: pairs("atLeast").filter_map(|(path, value)| Some((path.clone(), value.as_f64()?))).collect(),
    }
}

fn with_process(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    let method = || text(arguments, "method");
    match name {
        "notify" => {
            let params = arguments.get("params").cloned().unwrap_or(Value::Null);
            running(reach, arguments)?.notify(method()?, params).map(|()| Value::Null)
        }
        "waitFor" => {
            let Some(process) = found(reach, arguments)? else { return Ok(Value::Null) };
            let waited = wait(reach, arguments, Duration::ZERO);
            Ok(process.wait_for(method()?, &matching(arguments), waited, &reach.workspace.stop).unwrap_or(Value::Null))
        }
        "kept" => Ok(found(reach, arguments)?
            .map_or_else(Vec::new, |process| process.kept(text(arguments, "method").unwrap_or_default()))
            .into()),
        "forget" => {
            if let Some(process) = found(reach, arguments)? {
                process.forget(method()?, arguments.get("value").unwrap_or(&Value::Null));
            }
            Ok(Value::Null)
        }
        "state" => Ok(found(reach, arguments)?.map_or(Value::Null, |process| process.state())),
        "setState" => {
            running(reach, arguments)?.set_state(arguments.get("value").cloned().unwrap_or(Value::Null));
            Ok(Value::Null)
        }
        "next" => Ok(json!(running(reach, arguments)?.next(text(arguments, "name")?))),
        "output" => Ok(json!(found(reach, arguments)?.map(|process| process.output()).unwrap_or_default())),
        other => Err(format!("ctx.{SPACE}.{other} is not a function")),
    }
}
