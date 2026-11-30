use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use processes::{Installs, Launch, Listed, Opened, Pool, Step, Wanted};
use serde_json::{Value, json};

use super::host::Local;

const FOLDER: &str = "plugins";
const START_WAIT: Duration = Duration::from_secs(10 * 60);
const INSTALL_WAIT: Duration = Duration::from_secs(10 * 60);

static DATA: OnceLock<PathBuf> = OnceLock::new();
static MACHINE: OnceLock<Machine> = OnceLock::new();
static NEVER: AtomicBool = AtomicBool::new(false);

struct Machine {
    pool: Pool,
    installs: Option<Installs>,
}

pub fn keep_data(folder: PathBuf) {
    if DATA.set(folder).is_err() {
        tracing::debug!("the providers' data folder was already chosen");
    }
}

pub fn stop_processes() {
    if let Some(machine) = MACHINE.get() {
        machine.pool.stop_all();
    }
}

fn machine() -> &'static Machine {
    MACHINE.get_or_init(|| {
        let root = DATA
            .get()
            .cloned()
            .or_else(|| platform::local_data_dir(brand::NAME, brand::COMMAND).map(|data| data.join(FOLDER)));
        let installs = root.map(|root| Installs::new(root, Arc::new(crate::model::fetch::NetFetch)));
        Machine { pool: Pool::default(), installs }
    })
}

fn installs() -> Result<&'static Installs, String> {
    machine().installs.as_ref().ok_or_else(|| "there is no data folder for providers on this machine".to_owned())
}

fn text<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
    arguments.get(name).and_then(Value::as_str).ok_or_else(|| format!("`{name}` must be a text"))
}

fn waited(arguments: &Value, most: Duration) -> Duration {
    arguments.get("waitMs").and_then(Value::as_u64).map_or(most, Duration::from_millis).min(most)
}

pub fn answer(local: &Local, function: &str, arguments: &Value) -> Option<Result<Value, String>> {
    let (space, name) = function.split_once('.')?;
    match space {
        "process" => Some(process(local.provider, name, arguments)),
        "install" => Some(install(local, name, arguments)),
        _ => None,
    }
}

fn key_of(provider: &str, arguments: &Value) -> Result<String, String> {
    let key = text(arguments, "key")?;
    if key.is_empty() || key.contains('\u{0}') {
        return Err("a process key must be a plain text".into());
    }
    Ok(format!("{provider}\u{0}{key}"))
}

fn process(provider: &str, name: &str, arguments: &Value) -> Result<Value, String> {
    let pool = &machine().pool;
    match name {
        "which" => {
            Ok(processes::which(arguments.as_str().unwrap_or_default()).map_or(Value::Null, |found| json!(found)))
        }
        "start" => start(provider, arguments),
        "status" => Ok(json!(pool.status(&key_of(provider, arguments)?).name())),
        "stop" => {
            pool.stop(&key_of(provider, arguments)?);
            Ok(Value::Null)
        }
        "output" => {
            Ok(json!(pool.get(&key_of(provider, arguments)?).map(|process| process.output()).unwrap_or_default()))
        }
        other => Err(format!("ctx.process.{other} is not a function")),
    }
}

fn start(provider: &str, arguments: &Value) -> Result<Value, String> {
    let folder = installs()?.folder(provider)?;
    let mut options = arguments.clone();
    if let Some(fields) = options.as_object_mut() {
        fields.insert("cwd".into(), json!(folder));
    }
    let launch = Launch::read(&options)?;
    let key = key_of(provider, arguments)?;
    match machine().pool.open(&key, &launch, waited(arguments, START_WAIT), &NEVER)? {
        Opened::Ready { process, started, .. } => {
            Ok(json!({ "state": "running", "started": started, "port": process.port() }))
        }
        Opened::Starting => Ok(json!({ "state": "starting" })),
    }
}

fn install(local: &Local, name: &str, arguments: &Value) -> Result<Value, String> {
    let installs = installs()?;
    let plugin = local.provider;
    match name {
        "folder" => Ok(json!(installs.folder(plugin)?)),
        "list" => Ok(Value::Array(installs.list(plugin)?.iter().map(listed).collect())),
        "remove" => installs.remove(plugin, text(arguments, "name")?).map(|()| Value::Null),
        "status" => {
            let wanted = Wanted { plugin, name: text(arguments, "name")?, program: text(arguments, "program")? };
            installs.status(&wanted).map(|status| shown(&status))
        }
        "run" => {
            let wanted = Wanted { plugin, name: text(arguments, "name")?, program: text(arguments, "program")? };
            let steps: Vec<Step> = serde_json::from_value(arguments.get("steps").cloned().unwrap_or(Value::Null))
                .map_err(|error| format!("the install steps: {error}"))?;
            let ran = installs.run(&wanted, steps, local.signing_in, waited(arguments, INSTALL_WAIT), &NEVER)?;
            Ok(shown(&ran))
        }
        other => Err(format!("ctx.install.{other} is not a function")),
    }
}

fn shown(status: &processes::InstallStatus) -> Value {
    let mut shown = processes::stated(&status.state);
    shown["program"] = json!(status.program);
    shown["received"] = json!(status.received);
    shown["total"] = json!(status.total);
    shown
}

fn listed(found: &Listed) -> Value {
    let mut shown = processes::stated(&found.state);
    shown["name"] = json!(found.name);
    shown["received"] = json!(found.received);
    shown["total"] = json!(found.total);
    shown["files"] = found.files.iter().map(|(path, bytes)| json!({ "path": path, "bytes": bytes })).collect();
    shown
}
