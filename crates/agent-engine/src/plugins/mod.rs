mod after;
mod start;
#[cfg(test)]
#[cfg(unix)]
mod surface_tests;
mod ties;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tools::Workspace;
use crate::tools::script_modules::{Call, Loaded};

pub use crate::model::fetch::NetFetch;
pub use start::equip;
pub(crate) use ties::owner_of;

const FOLDER: &str = "plugins/";
const MOST_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub key: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone)]
pub struct Plugin {
    pub name: String,
    pub path: String,
    pub source: String,
    pub sections: Vec<Section>,
    pub after_write: Option<Duration>,
    pub starts: bool,
    pub tools: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Host {
    pub pool: Arc<processes::Pool>,
    pub installs: Option<Arc<processes::Installs>>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host").field("installs", &self.installs).finish_non_exhaustive()
    }
}

impl Host {
    pub fn with_data(folder: PathBuf) -> Self {
        let installs = processes::Installs::new(folder, Arc::new(NetFetch));
        Self { pool: Arc::default(), installs: Some(Arc::new(installs)) }
    }

    pub fn data(&self, plugin: &str) -> Option<PathBuf> {
        let installs = self.installs.as_ref()?;
        installs.folder(plugin).inspect_err(|error| tracing::warn!(%error, "a plugin has no data folder")).ok()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub host: Host,
    pub plugins: Vec<Plugin>,
    pub facts: BTreeMap<String, Value>,
    pub lines: Vec<String>,
    pub settings: Vec<(String, Value, bool)>,
}

impl Session {
    pub fn facts(&self) -> Value {
        Value::Object(self.facts.iter().map(|(name, facts)| (name.clone(), facts.clone())).collect())
    }

    fn settings_of(&self, plugin: &Plugin) -> Value {
        let layers = |key: &str| -> Value {
            let of_key = self.settings.iter().filter(|(found, _, _)| found == key);
            Value::Array(of_key.map(|(_, value, owners)| json!({ "value": value, "owners": owners })).collect())
        };
        Value::Object(plugin.sections.iter().map(|section| (section.key.clone(), layers(&section.key))).collect())
    }

    pub(crate) fn data_for(&self, plugin: &Plugin, workspace: &Workspace) -> Value {
        let mut data = json!({
            "cwd": workspace.cwd.display().to_string(),
            "session": workspace.session_id,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "settings": self.settings_of(plugin),
            "data": self.host.data(&plugin.name).map(|folder| folder.display().to_string()),
            "plugins": self.facts(),
        });
        if let Some(facts) = self.facts.get(&plugin.name) {
            data["facts"] = facts.clone();
        }
        data
    }
}

fn section_of(path: &str, value: &Value) -> Option<Section> {
    let key = value["key"].as_str().filter(|key| !key.is_empty())?;
    let schema = value.get("schema").cloned().filter(Value::is_object);
    if schema.is_none() {
        tracing::warn!(path, key, "a plugin's settings section has no schema");
    }
    let description = value["description"].as_str().unwrap_or_default().to_owned();
    Some(Section { key: key.to_owned(), description, schema: schema? })
}

fn read(path: &str, source: String) -> Result<Plugin, String> {
    let loaded = crate::tools::script_modules::given(path, &source)?;
    let spec = loaded.value("spec")?;
    let name = spec["name"].as_str().filter(|name| processes::plain(name)).ok_or("spec.name must be a plain name")?;
    let sections = spec["settings"].as_array().into_iter().flatten().filter_map(|value| section_of(path, value)).collect();
    let after_write = loaded.exports("afterWrite").then(|| {
        let seconds = spec["afterWrite"]["timeoutSeconds"].as_f64().filter(|seconds| *seconds > 0.0).unwrap_or(5.0);
        Duration::from_secs_f64(seconds).min(MOST_AFTER)
    });
    let listed = spec["tools"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let (tools, starts) = (listed.map(str::to_owned).collect(), loaded.exports("sessionStart"));
    Ok(Plugin { name: name.to_owned(), path: path.to_owned(), sections, after_write, starts, tools, source })
}

fn top_level(path: &str) -> bool {
    let rest = path.trim_start_matches(FOLDER);
    (rest.ends_with(".ts") || rest.ends_with(".js")) && !rest.ends_with(".d.ts") && !rest.contains('/')
}

type Parsed = BTreeMap<(String, u64), Option<Plugin>>;

fn parsed_once(path: &str, source: String) -> Option<Plugin> {
    static PARSED: OnceLock<Mutex<Parsed>> = OnceLock::new();
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&source, &mut hasher);
    let key = (path.to_owned(), std::hash::Hasher::finish(&hasher));
    let cache = PARSED.get_or_init(Mutex::default);
    if let Some(found) = cache.lock().ok().and_then(|parsed| parsed.get(&key).cloned()) {
        return found;
    }
    let found = read(path, source).inspect_err(|error| tracing::warn!(path, %error, "a plugin does not load")).ok();
    if let Ok(mut parsed) = cache.lock() {
        parsed.insert(key, found.clone());
    }
    found
}

pub fn declared() -> Vec<Plugin> {
    let paths = content::listed(FOLDER).into_iter().filter(|path| top_level(path));
    let found = paths.filter_map(|path| content::source(&path).and_then(|source| parsed_once(&path, source))).collect();
    ties::distinct(found, &|plugin| content::homes::of(&plugin.path))
        .into_iter()
        .filter(|plugin| !ties::taken_over(&plugin.path, &plugin.source))
        .collect()
}

#[cfg(test)]
pub(crate) fn session_of(host: Host, sources: &[(&str, &str)]) -> Session {
    let plugins = sources.iter().filter_map(|(path, source)| read(path, (*source).to_owned()).ok()).collect();
    Session { host, plugins, ..Session::default() }
}

pub fn sections() -> Vec<Section> {
    declared().into_iter().flat_map(|plugin| plugin.sections).collect()
}

pub(crate) struct Run<'a> {
    pub plugin: &'a Plugin,
    pub export: &'a str,
    pub arguments: &'a [Value],
    pub limit: Duration,
}

pub(crate) fn run(workspace: &Workspace, session: &Session, run: &Run<'_>) -> Result<Value, String> {
    let loaded: Loaded = crate::tools::script_modules::given(&run.plugin.path, &run.plugin.source)?;
    let streams = crate::model::script_http::Streams::default();
    let effects = [crate::tools::Effect::ReadTree(workspace.place("."))];
    let deadline = Instant::now() + run.limit;
    let reach = crate::tools::host::Reach {
        workspace,
        fence: crate::tools::host::Fence::of(&effects).owned_by(crate::tools::host::Owner::Plugin(&run.plugin.name)),
        streams: Some(&streams),
        deadline: Some(deadline),
    };
    let data = session.data_for(run.plugin, workspace);
    let stop = workspace.stop.flag();
    let crashed = format!("the plugin {} crashed", run.plugin.name);
    let (arguments, export) = (run.arguments.to_vec(), run.export);
    crate::tools::script_bridge::hosted(
        &crashed,
        move |host| {
            let call = Call { export, arguments: &arguments, data: &data, limit: script::Limit::Wall(run.limit) };
            loaded.run(call, host, stop)
        },
        |function, arguments| crate::tools::host::call(&reach, function, &arguments),
    )
}

impl Workspace {
    pub fn plugin_notes(&self, path: &std::path::Path, before: &str, after: &str) -> String {
        let Some(session) = self.services.plugins.as_ref() else { return String::new() };
        after::notes(self, session, path, before, after)
    }
}
