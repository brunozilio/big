use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use processes::{Asked, Change, Installs, Launch, Opened, Pool};
use serde_json::{Value, json};

use super::host::Local;

const FOLDER: &str = "plugins";
const LAYER: &str = "providers";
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

#[cfg(test)]
pub fn sweep_processes(now: std::time::Instant) {
    machine().pool.sweep(now);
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
            .or_else(|| platform::local_data_dir(brand::NAME, brand::COMMAND).map(|data| data.join(FOLDER).join(LAYER)));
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

const HERE: &str = "which";

pub(super) const PROCESS_CALLS: [&str; 6] = ["which", "start", "status", "stop", "output", "list"];

fn prefix_of(provider: &str) -> String {
    format!("{provider}\u{0}")
}

fn key_of(provider: &str, arguments: &Value) -> Result<String, String> {
    let key = text(arguments, "key")?;
    if key.is_empty() || key.contains('\u{0}') {
        return Err("a process key must be a plain text".into());
    }
    Ok(format!("{}{key}", prefix_of(provider)))
}

fn process(provider: &str, name: &str, arguments: &Value) -> Result<Value, String> {
    if !PROCESS_CALLS.contains(&name) {
        return Err(format!("ctx.process.{name} is not a function"));
    }
    if name != HERE
        && let Some(answer) = super::lender::call(provider, name, arguments)
    {
        return answer;
    }
    lent(provider, name, arguments)
}

pub fn lent(provider: &str, name: &str, arguments: &Value) -> Result<Value, String> {
    let pool = &machine().pool;
    match name {
        "which" => Ok(processes::which_asked(arguments)),
        "start" => start(provider, arguments),
        "status" => Ok(json!(pool.status(&key_of(provider, arguments)?).name())),
        "stop" => {
            let key = key_of(provider, arguments)?;
            let stopping = processes::Stopping { keys: &[&key], most: START_WAIT, stop: &NEVER };
            Ok(processes::stop_call(pool, arguments, &stopping))
        }
        "list" => Ok(processes::listed_processes(pool, &[&prefix_of(provider)])),
        "output" => {
            Ok(json!(pool.lease(&key_of(provider, arguments)?).map(|process| process.output()).unwrap_or_default()))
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
    let signing_in = local.signing_in;
    let consent = move |change: Change, _: &str| change == Change::Remove || signing_in;
    let asked = Asked { plugin: local.provider, consent: &consent, wait: INSTALL_WAIT, stop: &NEVER };
    let installs = installs()?;
    if let Some(wanted) = arguments["name"].as_str().filter(|_| signing_in && name == "run") {
        installs.again(local.provider, wanted);
    }
    processes::install_call(installs, name, arguments, &asked)
}
