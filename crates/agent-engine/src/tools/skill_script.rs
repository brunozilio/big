use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::Starter;
use super::script_modules::{Call, Loaded};
use super::script_tool::{Origin, ScriptAccess};
use script::Limit;

const MOST_RUNNING: Duration = Duration::from_secs(60);

pub struct Described {
    pub name: Option<String>,
    pub description: String,
    pub model_invocation: bool,
}

pub fn is_script(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "js")
}

fn loaded(path: &Path) -> Result<Loaded, String> {
    let shown = path.display().to_string();
    super::script_modules::loaded(&shown).map_err(|error| format!("{shown}: {error}"))
}

pub fn describe(path: &Path) -> Option<Described> {
    let loaded = loaded(path).inspect_err(|error| tracing::warn!(%error, "a skill script does not load")).ok()?;
    let read = |name: &str| loaded.value(name).ok().filter(|value| !value.is_null());
    let text = |name: &str| read(name).and_then(|value| value.as_str().map(str::to_owned));
    Some(Described {
        name: text("name"),
        description: text("description").unwrap_or_default(),
        model_invocation: read("modelInvocation").and_then(|value| value.as_bool()).unwrap_or(true),
    })
}

#[derive(Debug, Clone)]
pub struct Granted {
    pub access: ScriptAccess,
    pub origin: Origin,
    pub starter: Starter,
}

pub fn render(path: &Path, args: &str, cwd: &Path, granted: &Granted) -> Result<String, String> {
    let loaded = loaded(path)?;
    let shown = path.display().to_string();
    let capabilities = loaded.capabilities(&shown)?;
    let stop = Arc::new(AtomicBool::new(false));
    let host: Arc<dyn script::Host> = Arc::new(super::script_io::StandaloneHost {
        cwd: cwd.to_path_buf(),
        access: granted.access,
        origin: granted.origin,
        starter: granted.starter.clone(),
        stop: Arc::clone(&stop),
        cancel: crate::model::CancellationToken::new(),
        script: format!("the skill script {shown}"),
        capabilities,
    });
    let data = json!({ "cwd": cwd.display().to_string(), "args": args, "base": path.parent().map(|dir| dir.display().to_string()) });
    let arguments = [json!(args)];
    let call = Call { export: "default", arguments: &arguments, data: &data, limit: Limit::Wall(MOST_RUNNING) };
    let value = loaded.run(call, host, stop)?;
    Ok(match value {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    })
}
