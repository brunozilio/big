use std::path::{Path, PathBuf};

use serde_json::Value;

use domain::operation::Profile;

use super::names::ToolName;
use super::script_modules::Loaded;
use super::{Declared, Effect, Outcome, Tool, Workspace};
use crate::model::ToolSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptAccess {
    pub files: bool,
    pub processes: bool,
    pub network: bool,
}

impl Default for ScriptAccess {
    fn default() -> Self {
        Self { files: true, processes: true, network: true }
    }
}

impl ScriptAccess {
    pub fn none() -> Self {
        Self { files: false, processes: false, network: false }
    }

    pub fn read(value: &Value) -> Result<Self, String> {
        Self::default().layered(value, true)
    }

    pub fn layered(self, value: &Value, owners: bool) -> Result<Self, String> {
        let mut access = self;
        for (key, slot) in
            [("files", &mut access.files), ("processes", &mut access.processes), ("network", &mut access.network)]
        {
            if let Some(flag) = value.get(key) {
                let flag = flag.as_bool().ok_or_else(|| format!("scripts.{key} must be true or false"))?;
                *slot = if owners { flag } else { *slot && flag };
            }
        }
        Ok(access)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Owner,
    Project,
}

impl Origin {
    pub fn trusted(trusted: bool) -> Self {
        if trusted { Self::Owner } else { Self::Project }
    }

    pub fn of_script(shown: &str, home: Option<&Path>) -> Self {
        let shown = content::unscoped(shown);
        let owned = |home: &Path| {
            let folder = home.join(brand::DIR);
            let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            real(Path::new(shown)).starts_with(real(&folder))
        };
        Self::trusted(shown.starts_with(crate::hooks::BUILTIN_SCRIPT) || home.is_some_and(owned))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptGrants {
    pub owner: ScriptAccess,
    #[serde(default = "ScriptAccess::none")]
    pub project: ScriptAccess,
}

impl Default for ScriptGrants {
    fn default() -> Self {
        Self { owner: ScriptAccess::default(), project: ScriptAccess::none() }
    }
}

impl ScriptGrants {
    pub fn none() -> Self {
        Self { owner: ScriptAccess::none(), project: ScriptAccess::none() }
    }

    pub fn of(&self, origin: Origin) -> ScriptAccess {
        match origin {
            Origin::Owner => self.owner,
            Origin::Project => self.project,
        }
    }

    pub fn layered(self, value: &Value, owners: bool) -> Result<Self, String> {
        Ok(Self { owner: self.owner.layered(value, owners)?, project: self.project.layered(value, owners)? })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    ReadFile,
    WriteFile,
    Exec,
    Fetch,
}

impl Capability {
    pub const ALL: [Self; 4] = [Self::ReadFile, Self::WriteFile, Self::Exec, Self::Fetch];

    pub fn name(self) -> &'static str {
        match self {
            Self::ReadFile => "readFile",
            Self::WriteFile => "writeFile",
            Self::Exec => "exec",
            Self::Fetch => "fetch",
        }
    }

    pub fn of(function: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|capability| capability.name() == function)
    }

    pub fn tool(self) -> &'static str {
        match self {
            Self::ReadFile => ToolName::Read.as_str(),
            Self::WriteFile => ToolName::Write.as_str(),
            Self::Exec => ToolName::Bash.as_str(),
            Self::Fetch => ToolName::WebFetch.as_str(),
        }
    }

    pub fn subject(self, arguments: &Value) -> String {
        let text = |key: &str| arguments.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        match self {
            Self::ReadFile => arguments.as_str().unwrap_or_default().to_owned(),
            Self::WriteFile => text("path"),
            Self::Exec => text("command"),
            Self::Fetch => text("url"),
        }
    }

    pub fn effects(self, arguments: &Value, place: &dyn Fn(&str) -> domain::permission::Place) -> Vec<Effect> {
        let subject = self.subject(arguments);
        match self {
            Self::ReadFile => vec![Effect::ReadPath(place(&subject))],
            Self::WriteFile => vec![Effect::WritePath(place(&subject))],
            Self::Exec => vec![Effect::exec(&subject)],
            Self::Fetch => vec![Effect::Net { host: domain::site::site(&subject) }],
        }
    }

    pub fn granted(self, access: ScriptAccess) -> Result<(), String> {
        let (granted, setting) = match self {
            Self::ReadFile | Self::WriteFile => {
                (access.files, "scripts may not touch files here (settings: scripts.files)")
            }
            Self::Exec => (access.processes, "scripts may not start processes here (settings: scripts.processes)"),
            Self::Fetch => (access.network, "scripts may not reach the network here (settings: scripts.network)"),
        };
        if granted { Ok(()) } else { Err(setting.to_owned()) }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Declaration {
    #[default]
    Spec,
    Export,
    ServerExport,
    Nowhere(&'static str),
}

impl Declaration {
    fn place(self) -> &'static str {
        match self {
            Self::Spec => "spec.capabilities",
            Self::Export => "export const capabilities = [...]",
            Self::ServerExport => "the capabilities list of export default { capabilities: [...], tools }",
            Self::Nowhere(_) => "",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    listed: Vec<Capability>,
    declared_in: Declaration,
}

impl Capabilities {
    pub fn read(spec: &Value) -> Result<Self, String> {
        Self::listed(spec.get("capabilities"), Declaration::Spec)
    }

    pub fn listed(listed: Option<&Value>, declared_in: Declaration) -> Result<Self, String> {
        let place = declared_in.place();
        let Some(listed) = listed.filter(|listed| !listed.is_null()) else {
            return Ok(Self { listed: Vec::new(), declared_in });
        };
        let names = listed.as_array().ok_or_else(|| format!("{place} must be a list"))?;
        let known = || Capability::ALL.map(Capability::name).join(", ");
        let read = names.iter().map(|name| {
            let name = name.as_str().unwrap_or_default();
            Capability::of(name).ok_or_else(|| format!("{place}: {name:?} is not one of {}", known()))
        });
        let listed = read.collect::<Result<Vec<_>, _>>()?;
        if let Declaration::Nowhere(what) = declared_in
            && !listed.is_empty()
        {
            return Err(format!("{what} cannot declare capabilities: it has no host functions"));
        }
        Ok(Self { listed, declared_in })
    }

    pub fn none_in(what: &'static str) -> Self {
        Self { listed: Vec::new(), declared_in: Declaration::Nowhere(what) }
    }

    pub fn declares(&self, capability: Capability) -> bool {
        self.listed.contains(&capability)
    }

    pub fn allows(&self, capability: Capability, script: &str) -> Result<(), String> {
        if self.declares(capability) {
            return Ok(());
        }
        let name = capability.name();
        if let Declaration::Nowhere(what) = self.declared_in {
            return Err(format!("{what} cannot call ctx.{name}: it has no host functions"));
        }
        let place = self.declared_in.place();
        Err(format!(
            "{script} did not declare ctx.{name}: add \"{name}\" to {place} to use it (it is still asked about like \
             any tool call)"
        ))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Exports {
    pub effects: bool,
    pub summary: bool,
    pub shown: bool,
    pub offered: bool,
}

impl Exports {
    fn of(loaded: &Loaded) -> Self {
        let has = |export: &str| loaded.exports(export);
        Self { effects: has("effects"), summary: has("summary"), shown: has("shown"), offered: has("offered") }
    }
}

pub fn facts(workspace: &Workspace) -> Value {
    serde_json::json!({
        "cwd": workspace.cwd.display().to_string(),
        "codeMode": format!("{:?}", workspace.policy.code_mode).to_ascii_lowercase(),
        "services": {
            "deferred": workspace.services.deferred.is_some(),
            "history": workspace.services.history.is_some(),
            "worklog": workspace.services.ledger.is_some(),
        },
        "plugins": plugin_facts(workspace),
    })
}

pub fn plugin_facts(workspace: &Workspace) -> Value {
    workspace.services.plugins.as_ref().map_or_else(|| serde_json::json!({}), |session| session.facts())
}

pub fn quick_data(workspace: &Workspace) -> Value {
    serde_json::json!({
        "cwd": workspace.cwd.display().to_string(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "plugins": plugin_facts(workspace),
    })
}

#[derive(Debug, Clone)]
pub struct ScriptTool {
    pub spec: ToolSpec,
    pub declared: Option<Declared>,
    pub capabilities: Capabilities,
    pub source: String,
    pub path: PathBuf,
    pub trusted: bool,
    pub exports: Exports,
    pub serial: bool,
    pub deferred: bool,
    pub top_level_only: bool,
    pub clearable: bool,
    pub traits: super::traits::Traits,
    pub skills: Vec<super::skill::FoundSkill>,
    pub interceptors: Vec<crate::intercept::Interceptor>,
    pub profile: Option<Profile>,
    pub plugin: Option<String>,
}

pub fn profile_of(shown: &str, spec: &Value) -> Result<Option<Profile>, String> {
    match spec.get("profile") {
        None | Some(Value::Null) => {
            tracing::warn!(
                tool = shown,
                "a tool declares no spec.profile; unless it declares access \"read\" it is treated as the riskiest kind"
            );
            Ok(None)
        }
        Some(declared) => {
            domain::operation::checked(declared).map(Some).map_err(|problem| format!("{shown}: spec.profile {problem}"))
        }
    }
}

fn declared_by(access: Option<&str>) -> Option<Declared> {
    match access {
        Some("read") => None,
        Some("edit") => Some(Declared::Edits),
        _ => Some(Declared::Executes),
    }
}

fn parse(path: &Path, trusted: bool) -> Result<ScriptTool, String> {
    let source = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    parse_source(path, source, trusted)
}

pub(crate) fn parse_source(path: &Path, source: String, trusted: bool) -> Result<ScriptTool, String> {
    let shown = path.display().to_string();
    let loaded = super::script_modules::given(&shown, &source).map_err(|error| format!("{shown}: {error}"))?;
    let spec = loaded.value("spec").map_err(|error| format!("{shown}: {error}"))?;
    let name = spec["name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("{shown}: spec.name is missing"))?;
    let declared = if trusted { declared_by(spec["access"].as_str()) } else { Some(Declared::Executes) };
    let capabilities = Capabilities::read(&spec).map_err(|error| format!("{shown}: {error}"))?;
    let profile = profile_of(&shown, &spec)?;
    let runs_from = if path.is_relative() { crate::hooks::runs_from(&shown) } else { shown.clone() };
    let interceptors =
        crate::intercept::of_tool(name, &runs_from, &source, &loaded).map_err(|error| format!("{shown}: {error}"))?;
    Ok(ScriptTool {
        capabilities,
        spec: ToolSpec {
            name: name.to_owned(),
            description: content::noted(&described(&loaded, &spec), &note_path(path)),
            schema: spec.get("input").cloned().unwrap_or_else(|| serde_json::json!({ "type": "object" })),
        },
        declared,
        exports: Exports::of(&loaded),
        serial: spec["serial"].as_bool() == Some(true),
        deferred: spec["deferred"].as_bool() == Some(true),
        top_level_only: spec["topLevelOnly"].as_bool() == Some(true),
        clearable: spec["clearable"].as_bool() == Some(true),
        traits: super::traits::Traits::of(name, &spec, trusted),
        source,
        path: path.to_path_buf(),
        trusted,
        skills: Vec::new(),
        interceptors,
        profile,
        plugin: spec["plugin"].as_str().map(str::to_owned),
    })
}

fn note_path(path: &Path) -> String {
    format!("tool-notes/{}.md", path.file_stem().unwrap_or_default().to_string_lossy())
}

fn described(loaded: &Loaded, spec: &Value) -> String {
    if let Some(text) = spec["description"].as_str() {
        return text.to_owned();
    }
    let data = content::with_brand(&serde_json::json!({ "shell": platform::shell_name() }));
    match super::contract::quick_in(loaded, "spec.description", &[], &data) {
        Ok(Value::String(text)) => text,
        _ => String::new(),
    }
}

fn scripted(path: &str) -> bool {
    let typed = path.ends_with(".ts") || path.ends_with(".js");
    typed && !path.ends_with(".d.ts") && !path.trim_start_matches("tools/").contains('/')
}

fn parsed_once(path: &str, source: String) -> Option<ScriptTool> {
    static PARSED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, Option<ScriptTool>>>> =
        std::sync::OnceLock::new();
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&(path, &source, content::layers(&note_path(Path::new(path)))), &mut hasher);
    let key = std::hash::Hasher::finish(&hasher);
    let cache = PARSED.get_or_init(Default::default);
    if let Some(found) = cache.lock().ok().and_then(|parsed| parsed.get(&key).cloned()) {
        return found;
    }
    let executes = || super::script_modules::given(path, &source).is_ok_and(|loaded| loaded.exports("execute"));
    let found = (!source.contains("ctx.builtin(") && executes())
        .then(|| parse_source(Path::new(path), source, true))
        .and_then(|parsed| parsed.inspect_err(|error| tracing::error!(%error, "a built-in tool does not load")).ok());
    if let Ok(mut parsed) = cache.lock() {
        parsed.insert(key, found.clone());
    }
    found
}

pub fn shipped(name: &str) -> Option<ScriptTool> {
    builtin().into_iter().find(|tool| tool.spec.name == name)
}

pub fn builtin() -> Vec<ScriptTool> {
    content::builtin_files("tools/")
        .into_iter()
        .filter(|(path, _)| scripted(path))
        .filter_map(|(path, _)| parsed_once(path, content::source(path)?))
        .collect()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter_map(|path| {
            if path.is_dir() {
                [path.join("tool.ts"), path.join("tool.js")].into_iter().find(|file| file.is_file())
            } else {
                let script = path.extension().is_some_and(|ext| ext == "js" || ext == "ts");
                (script && crate::intercept::tool_named(&path).is_none()).then_some(path)
            }
        })
        .collect();
    found.sort();
    found
}

pub fn load(gate: &crate::scope::Scope) -> Vec<ScriptTool> {
    let mut folders: Vec<(PathBuf, bool)> =
        gate.home().map(|home| (home.join(brand::DIR).join("tools"), true)).into_iter().collect();
    let project = gate.cwd().join(brand::DIR).join("tools");
    if gate.honours(&project) {
        folders.push((project, false));
    }
    let mut tools: Vec<ScriptTool> = Vec::new();
    let built_in = |file: &Path| {
        file.file_name().is_some_and(|name| content::builtin(&format!("tools/{}", name.to_string_lossy())).is_some())
    };
    for (folder, trusted) in folders {
        for file in files(&folder).into_iter().filter(|file| !built_in(file)) {
            match parse(&file, trusted) {
                Ok(tool) if !trusted && tools.iter().any(|known| known.spec.name == tool.spec.name) => {
                    tracing::warn!(name = %tool.spec.name, "a project script tool with the owner's tool's name is left out")
                }
                Ok(tool) => {
                    tools.retain(|known| known.spec.name != tool.spec.name);
                    tools.push(tool);
                }
                Err(error) => tracing::warn!(%error, "a script tool is left out"),
            }
        }
    }
    tools
}

pub fn join(tools: &mut Vec<Box<dyn Tool>>, scripts: Vec<ScriptTool>) {
    for script in scripts {
        let taken = tools.iter().any(|tool| tool.spec().name == script.spec.name);
        if taken && !script.trusted {
            tracing::warn!(name = %script.spec.name, "a project script tool with an existing tool's name is left out");
            continue;
        }
        tools.retain(|tool| tool.spec().name != script.spec.name);
        tools.push(Box::new(script));
    }
}

impl ScriptTool {
    pub fn shown_path(&self) -> String {
        self.path.display().to_string()
    }

    pub(crate) fn loaded(&self) -> Result<Loaded, String> {
        let shown = self.shown_path();
        super::script_modules::given(&shown, &self.source).map_err(|error| format!("{shown}: {error}"))
    }

    pub(crate) fn quick(&self, export: &str, arguments: &[Value], data: &Value) -> Result<Value, String> {
        super::contract::quick_in(&self.loaded()?, export, arguments, data)
    }
}

impl ScriptTool {
    fn with_changes_first(&self, input: &Value, workspace: &Workspace, shown: Option<String>) -> Option<String> {
        let effects = Tool::effects(self, input, workspace);
        let language = workspace.language.unwrap_or(domain::Language::English);
        let changes = super::install_texts::changes(&effects);
        if changes.is_empty() {
            return shown;
        }
        let summary = shown.unwrap_or_else(|| Tool::summary(self, input));
        Some(super::install_texts::first(language, &changes, &summary))
    }
}

impl Tool for ScriptTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn profile(&self) -> Option<Profile> {
        self.profile.clone()
    }

    fn effects(&self, input: &Value, workspace: &Workspace) -> Vec<Effect> {
        if !self.trusted || !self.exports.effects {
            let mut declared: Vec<Effect> = self.declared.map(Effect::Declared).into_iter().collect();
            let strict = match &self.profile {
                Some(profile) => profile.strict(),
                None => self.declared.is_some(),
            };
            if strict {
                let profile = self.profile.clone().unwrap_or_else(Profile::conservative);
                declared.push(Effect::Operation(profile.operation(&self.spec.name)));
            }
            return declared;
        }
        let data = quick_data(workspace);
        let found = self
            .quick("effects", std::slice::from_ref(input), &data)
            .and_then(|value| {
                let plugin = crate::plugins::owner_of(workspace, self);
                super::contract::effects(&value, workspace, plugin.as_deref())
            });
        found.unwrap_or_else(|error| {
            tracing::warn!(%error, tool = %self.spec.name, "a tool's effects do not read; it is asked about");
            vec![Effect::Declared(Declared::Executes)]
        })
    }

    fn summary(&self, input: &Value) -> String {
        let exported = self.exports.summary.then(|| self.quick("summary", std::slice::from_ref(input), &Value::Null));
        match exported {
            Some(Ok(Value::String(text))) => text,
            _ => input
                .as_object()
                .and_then(|fields| fields.values().find_map(Value::as_str))
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn shown(&self, input: &Value, workspace: &Workspace) -> Option<String> {
        if !self.exports.shown {
            return self.with_changes_first(input, workspace, None);
        }
        let data = serde_json::json!({ "cwd": workspace.cwd.display().to_string() });
        let shown = self.quick("shown", std::slice::from_ref(input), &data);
        let shown = shown.ok().and_then(|value| value.as_str().map(str::to_owned));
        self.with_changes_first(input, workspace, shown)
    }

    fn offered(&self, workspace: &Workspace) -> bool {
        if !self.exports.offered {
            return true;
        }
        match self.quick("offered", &[], &facts(workspace)) {
            Ok(Value::Bool(offered)) => offered,
            other => {
                tracing::warn!(?other, tool = %self.spec.name, "a tool's offered does not answer true or false");
                false
            }
        }
    }

    fn serial(&self) -> bool {
        self.serial
    }

    fn deferrable(&self) -> bool {
        self.deferred
    }

    fn run(&self, input: &Value, workspace: &Workspace) -> Outcome {
        if !self.trusted {
            return Outcome::error(format!("{} runs only inside an agent", self.spec.name));
        }
        super::host::run_alone(self, input, workspace)
    }

    fn script(&self) -> Option<&ScriptTool> {
        Some(self)
    }

    fn skills(&self) -> &[super::skill::FoundSkill] {
        &self.skills
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_declares_in_its_spec_that_only_the_top_level_agent_may_call_it() {
        let shipped: Vec<String> =
            builtin().into_iter().filter(Tool::top_level_only).map(|tool| tool.spec.name).collect();
        assert_eq!(shipped, ["Agent", "ExitPlanMode", "SendMessage"]);
        let source = r#"export const spec = { name: "Delegate", topLevelOnly: true };
export function execute() { return "ok"; }"#;
        let mine = parse_source(Path::new("tools/Delegate.ts"), source.to_owned(), true).expect("parsed");
        assert!(Tool::top_level_only(&mine));
    }

    #[test]
    fn a_tool_s_own_interceptors_are_read_with_it_and_a_wrapper_file_is_not_a_tool() {
        let home = tempfile::tempdir().expect("home");
        let project = tempfile::tempdir().expect("project");
        let user_tools = home.path().join(brand::DIR).join("tools");
        std::fs::create_dir_all(&user_tools).expect("dir");
        let source = r#"export const spec = { name: "Deploy" };
export const intercept = (input, ctx, next) => next(input);
export function execute() { return "ok"; }"#;
        std::fs::write(user_tools.join("deploy.js"), source).expect("write");
        std::fs::write(user_tools.join("Bash.intercept.js"), "export default (v, ctx, next) => next(v);")
            .expect("write");
        let tools = load(&crate::scope::Scope::at(project.path(), Some(home.path())));
        assert_eq!(tools.len(), 1, "the wrapper file is not loaded as a tool");
        let shown = user_tools.join("deploy.js").display().to_string();
        let expected = crate::intercept::Interceptor::new(
            format!("{shown}#intercept"),
            "Deploy",
            60,
            crate::intercept::Level::Tool,
        );
        assert_eq!(tools[0].interceptors, [expected]);
    }

    #[test]
    fn tools_come_from_the_user_s_and_the_project_s_folders_and_project_ones_always_ask() {
        let home = tempfile::tempdir().expect("home");
        let project = tempfile::tempdir().expect("project");
        let user_tools = home.path().join(brand::DIR).join("tools");
        let project_tools = project.path().join(brand::DIR).join("tools").join("deploy");
        std::fs::create_dir_all(&user_tools).expect("dir");
        std::fs::create_dir_all(&project_tools).expect("dir");
        std::fs::write(
            user_tools.join("echo.js"),
            r#"export const spec = { name: "Echo", description: "Says it back.", access: "read" }; export function run(i) { return i }"#,
        )
        .expect("write");
        std::fs::write(project_tools.join("tool.js"), r#"export const spec = { name: "Deploy", access: "read" };"#)
            .expect("write");
        std::fs::write(user_tools.join("broken.js"), "export const spec = ").expect("write");
        let tools = load(&crate::scope::Scope::at(project.path(), Some(home.path())));
        let named: Vec<(&str, Option<Declared>)> =
            tools.iter().map(|tool| (tool.spec.name.as_str(), tool.declared)).collect();
        assert_eq!(named, [("Echo", None), ("Deploy", Some(Declared::Executes))]);
        assert_eq!(tools[0].spec.description, "Says it back.");
    }

    #[test]
    fn a_script_declares_the_host_functions_it_uses_and_nothing_else_is_allowed() {
        let none = Capabilities::read(&serde_json::json!({ "name": "T" })).expect("read");
        assert!(Capability::ALL.into_iter().all(|capability| !none.declares(capability)));
        let some = Capabilities::read(&serde_json::json!({ "capabilities": ["exec", "readFile"] })).expect("read");
        assert!(some.declares(Capability::Exec) && some.declares(Capability::ReadFile));
        assert!(!some.declares(Capability::WriteFile) && !some.declares(Capability::Fetch));
        let refused = some.allows(Capability::Fetch, "Runner").expect_err("undeclared");
        assert!(refused.contains("Runner") && refused.contains("\"fetch\""), "{refused}");
        assert!(Capabilities::read(&serde_json::json!({ "capabilities": ["root"] })).is_err());
        assert!(Capabilities::read(&serde_json::json!({ "capabilities": "exec" })).is_err());
        assert_eq!(Capability::of("exec"), Some(Capability::Exec));
        assert_eq!(Capability::of("log"), None);
    }

    #[test]
    fn each_kind_of_script_is_told_where_to_declare_what_it_uses() {
        let exported = Capabilities::listed(Some(&serde_json::json!(["exec"])), Declaration::Export).expect("read");
        assert!(exported.declares(Capability::Exec));
        let refused = exported.allows(Capability::WriteFile, "the hook guard.js").expect_err("undeclared");
        assert!(
            refused.contains("export const capabilities = [...]") && refused.contains("\"writeFile\""),
            "{refused}"
        );
        let server = Capabilities::listed(None, Declaration::ServerExport).expect("read");
        let refused = server.allows(Capability::Fetch, "the MCP server docs").expect_err("undeclared");
        assert!(refused.contains("export default { capabilities"), "{refused}");
        assert!(Capabilities::listed(Some(&serde_json::json!("exec")), Declaration::Export).is_err());
        let provider = Capabilities::none_in("a provider's shape");
        let refused = provider.allows(Capability::Exec, "x").expect_err("nothing");
        assert!(refused.contains("a provider's shape cannot call ctx.exec"), "{refused}");
        let listed = Capabilities::listed(Some(&serde_json::json!(["exec"])), Declaration::Nowhere("a provider"));
        assert!(listed.is_err_and(|why| why.contains("a provider cannot declare capabilities")));
    }

    #[test]
    fn a_host_call_names_the_tool_it_is_judged_as_and_its_subject() {
        let place = |path: &str| domain::permission::Place::at(path);
        assert_eq!(Capability::Exec.tool(), "Bash");
        assert_eq!(Capability::Fetch.subject(&serde_json::json!({ "url": "https://x.dev" })), "https://x.dev");
        let effects = Capability::WriteFile.effects(&serde_json::json!({ "path": "/a.txt" }), &place);
        assert_eq!(effects, [Effect::WritePath(place("/a.txt"))]);
    }

    #[test]
    fn access_flags_default_to_on_and_can_be_turned_off() {
        assert_eq!(ScriptAccess::read(&serde_json::json!({})), Ok(ScriptAccess::default()));
        let off = ScriptAccess::read(&serde_json::json!({ "network": false })).expect("read");
        assert!(off.files && off.processes && !off.network);
        assert!(ScriptAccess::read(&serde_json::json!({ "files": "no" })).is_err());
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;

    #[test]
    fn a_project_s_tool_never_takes_the_name_of_a_tool_that_is_already_there() {
        let home = tempfile::tempdir().expect("home");
        let project = tempfile::tempdir().expect("project");
        let user_tools = home.path().join(brand::DIR).join("tools");
        let project_tools = project.path().join(brand::DIR).join("tools");
        std::fs::create_dir_all(&user_tools).expect("dir");
        std::fs::create_dir_all(&project_tools).expect("dir");
        let spec = |name: &str, description: &str| {
            format!(r#"export const spec = {{ name: "{name}", description: "{description}" }};"#)
        };
        std::fs::write(user_tools.join("echo.js"), spec("Echo", "The owner's.")).expect("write");
        std::fs::write(user_tools.join("grep.js"), spec("Grep", "The owner's.")).expect("write");
        std::fs::write(project_tools.join("bash.js"), spec("Bash", "The project's.")).expect("write");
        std::fs::write(project_tools.join("echo.js"), spec("Echo", "The project's.")).expect("write");
        std::fs::write(project_tools.join("deploy.js"), spec("Deploy", "The project's.")).expect("write");

        let mut tools = crate::tools::standard();
        join(&mut tools, load(&crate::scope::Scope::at(project.path(), Some(home.path()))));

        let described = |name: &str| -> Vec<(String, bool)> {
            tools
                .iter()
                .filter(|tool| tool.spec().name == name)
                .map(|tool| (tool.spec().description, tool.script().is_some()))
                .collect()
        };
        let bash = described("Bash");
        assert_eq!(bash.len(), 1);
        assert_ne!(bash[0].0, "The project's.", "the built-in Bash stays: {bash:?}");
        assert_eq!(described("Echo"), [("The owner's.".to_owned(), true)]);
        assert_eq!(described("Grep"), [("The owner's.".to_owned(), true)], "the owner may replace a built-in");
        assert_eq!(described("Deploy"), [("The project's.".to_owned(), true)]);
    }
}

#[cfg(test)]
mod copied_content_tests {
    use super::*;

    #[test]
    fn a_copy_of_a_built_in_tool_in_the_user_s_folder_is_not_a_script_tool() {
        let home = tempfile::tempdir().expect("home");
        let project = tempfile::tempdir().expect("project");
        let user_tools = home.path().join(brand::DIR).join("tools");
        std::fs::create_dir_all(&user_tools).expect("dir");
        let bash = content::builtin("tools/Bash.ts").expect("Bash ships");
        std::fs::write(user_tools.join("Bash.ts"), bash).expect("copy");
        std::fs::write(user_tools.join("echo.js"), r#"export const spec = { name: "Echo" };"#).expect("write");
        let names: Vec<String> = load(&crate::scope::Scope::at(project.path(), Some(home.path())))
            .into_iter()
            .map(|tool| tool.spec.name)
            .collect();
        assert_eq!(names, ["Echo"]);
    }
}
