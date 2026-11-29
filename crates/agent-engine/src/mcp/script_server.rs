use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use domain::mcp::{McpEndpoint, respond, text_result};
use serde_json::{Value, json};

use super::ServerSpec;
use crate::tools::script_io::StandaloneHost;
use crate::tools::script_modules::{self, Loaded};
use crate::tools::script_tool::{Capabilities, Declaration};
pub use crate::tools::script_tool::{Origin, ScriptAccess};

#[derive(Debug, Clone)]
pub struct Granted {
    pub access: ScriptAccess,
    pub origin: Origin,
}

pub fn found(folder: &Path, cwd: &Path, granted: &Granted) -> Vec<ServerSpec> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut servers: Vec<ServerSpec> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "js"))
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(ServerSpec::Script {
                name,
                path,
                cwd: cwd.to_path_buf(),
                access: granted.access,
                origin: granted.origin,
            })
        })
        .collect();
    servers.sort_by(|a, b| a.name().cmp(b.name()));
    servers
}

pub type Extra = Arc<dyn Fn(&str, &Value) -> Option<Result<Value, String>> + Send + Sync>;

struct Extended {
    extra: Extra,
    rest: StandaloneHost,
}

impl script::Host for Extended {
    fn call(&self, function: &str, arguments: Value) -> Result<Value, String> {
        match (self.extra)(function, &arguments) {
            Some(answer) => answer,
            None => script::Host::call(&self.rest, function, arguments),
        }
    }
}

pub struct ScriptServer {
    name: String,
    path: PathBuf,
    loaded: Loaded,
    cwd: PathBuf,
    access: ScriptAccess,
    origin: Origin,
    starter: crate::tools::Starter,
    busy: std::time::Duration,
    tools: Vec<Value>,
    sited: Vec<String>,
    instructions: Option<String>,
    capabilities: Capabilities,
    extra: Option<Extra>,
}

impl std::fmt::Debug for ScriptServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptServer").field("name", &self.name).field("path", &self.path).finish_non_exhaustive()
    }
}

impl ScriptServer {
    pub fn open(name: &str, path: &Path, cwd: &Path, access: ScriptAccess) -> Result<Self, String> {
        let shown = path.display().to_string();
        let loaded = script_modules::loaded(&shown).map_err(|error| format!("{shown}: {error}"))?;
        let exported = loaded.value("default").map_err(|error| format!("{shown}: {error}"))?;
        let tools: Vec<Value> = exported["tools"]
            .as_object()
            .ok_or_else(|| format!("{shown}: export default {{ tools: {{ … }} }}"))?
            .iter()
            .map(|(tool, spec)| {
                json!({
                    "name": tool,
                    "description": spec["description"].as_str().unwrap_or_default(),
                    "inputSchema": spec.get("input").cloned().unwrap_or_else(|| json!({ "type": "object" })),
                })
            })
            .collect();
        let capabilities = Capabilities::listed(exported.get("capabilities"), Declaration::ServerExport)
            .map_err(|error| format!("{shown}: {error}"))?;
        let sited = sited(&loaded, &tools);
        let instructions = exported["instructions"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned);
        let (name, path, cwd) = (name.to_owned(), path.to_path_buf(), cwd.to_path_buf());
        let starter = crate::tools::Starter::default();
        let busy = script::MOST_BUSY;
        let origin = Origin::Project;
        Ok(Self { name, path, loaded, cwd, access, origin, starter, busy, tools, sited, instructions, capabilities, extra: None })
    }

    #[must_use]
    pub fn extended(mut self, extra: Extra) -> Self {
        self.extra = Some(extra);
        self
    }

    pub fn tools(&self) -> &[Value] {
        &self.tools
    }

    pub fn instructions(&self) -> Option<&str> {
        self.instructions.as_deref()
    }

    fn host(&self, stop: &Arc<AtomicBool>) -> Arc<dyn script::Host> {
        let rest = StandaloneHost {
            cwd: self.cwd.clone(),
            access: self.access,
            origin: self.origin,
            starter: self.starter.clone(),
            stop: Arc::clone(stop),
            cancel: crate::model::CancellationToken::new(),
            script: format!("the MCP server {}", self.name),
            capabilities: self.capabilities.clone(),
        };
        match &self.extra {
            Some(extra) => Arc::new(Extended { extra: Arc::clone(extra), rest }),
            None => Arc::new(rest),
        }
    }

    fn run(&self, export: &str, arguments: &Value) -> Result<Value, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let host = self.host(&stop);
        let data = json!({ "cwd": self.cwd.display().to_string(), "server": self.name });
        let arguments = std::slice::from_ref(arguments);
        let limit = script::Limit::Busy(self.busy);
        let call = script_modules::Call { export, arguments, data: &data, limit };
        self.loaded.run(call, host, stop)
    }

    #[cfg(test)]
    #[must_use]
    pub fn busy_for(mut self, busy: std::time::Duration) -> Self {
        self.busy = busy;
        self
    }

    #[must_use]
    pub fn coming_from(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    fn call(&self, tool: &str, arguments: &Value) -> Value {
        if !self.tools.iter().any(|known| known["name"] == tool) {
            return text_result(format!("{} has no tool {tool}", self.name), true);
        }
        match self.run(&format!("default.tools.{tool}.run"), arguments) {
            Ok(Value::String(text)) => text_result(text, false),
            Ok(Value::Null) => text_result("", false),
            Ok(value) if value["content"].is_array() => value,
            Ok(value) => text_result(value.to_string(), false),
            Err(error) => text_result(error, true),
        }
    }
}

fn sited(loaded: &Loaded, tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .filter(|tool| loaded.exports(&format!("default.tools.{tool}.sites")))
        .map(str::to_owned)
        .collect()
}

impl McpEndpoint for ScriptServer {
    fn handle(&self, message: &Value) -> Option<Value> {
        let mut reply =
            respond(message, &self.name, || self.tools.clone(), |tool, arguments| Ok(self.call(tool, arguments)))?;
        if message["method"] == "initialize"
            && let Some(instructions) = &self.instructions
        {
            reply["result"]["instructions"] = json!(instructions);
        }
        Some(reply)
    }

    fn sites(&self, tool: &str, input: &Value) -> Option<Vec<Option<String>>> {
        if !self.sited.iter().any(|known| known == tool) {
            return None;
        }
        let found = match self.run(&format!("default.tools.{tool}.sites"), input) {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(%error, server = %self.name, tool, "a tool's sites do not read; the site is unknown");
                return Some(vec![None]);
            }
        };
        let listed = found.as_array().cloned().unwrap_or_default();
        Some(listed.iter().map(|site| site.as_str().map(str::to_owned)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_javascript_server_lists_and_runs_its_tools() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("math.js");
        std::fs::write(
            &file,
            r#"export default { tools: {
  add: { description: "Adds a and b.", input: { type: "object" }, run: (input) => String(input.a + input.b) },
  fail: { run: () => { throw new Error("nope") } },
} };"#,
        )
        .expect("server");
        let server = ScriptServer::open("math", &file, dir.path(), ScriptAccess::default()).expect("open");
        let listed = server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).expect("answer");
        assert_eq!(listed["result"]["tools"][0]["name"], "add");
        let call = |name: &str| json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": { "a": 2, "b": 3 } } });
        let added = server.handle(&call("add")).expect("answer");
        assert_eq!(added["result"]["content"][0]["text"], "5");
        let failed = server.handle(&call("fail")).expect("answer");
        assert_eq!(failed["result"]["isError"], true);
        let granted = Granted { access: ScriptAccess::default(), origin: Origin::Owner };
        assert_eq!(found(dir.path(), dir.path(), &granted).len(), 1);
    }

    #[test]
    fn a_javascript_server_declares_what_it_calls_and_runs_only_that() {
        let dir = tempfile::tempdir().expect("dir");
        let call = |tool: &str| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": {} } });
        let said = |server: &ScriptServer, tool: &str| {
            server.handle(&call(tool)).expect("answer")["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let undeclared = dir.path().join("undeclared.js");
        std::fs::write(
            &undeclared,
            r#"export default { tools: { go: { run: (input, ctx) => ctx.exec("touch made.txt").code } } };"#,
        )
        .expect("server");
        let server = ScriptServer::open("undeclared", &undeclared, dir.path(), ScriptAccess::default()).expect("open");
        let refused = said(&server, "go");
        assert!(refused.contains("did not declare ctx.exec") && refused.contains("capabilities: [...]"), "{refused}");

        let declared = dir.path().join("declared.js");
        std::fs::write(
            &declared,
            r#"export default { capabilities: ["exec"], tools: { go: { run: (input, ctx) => String(ctx.exec("touch made.txt").code) } } };"#,
        )
        .expect("server");
        let server = ScriptServer::open("declared", &declared, dir.path(), ScriptAccess::default()).expect("open");
        assert_eq!(said(&server, "go"), "0", "a declared call runs");
        assert!(dir.path().join("made.txt").exists());
        assert!(ScriptServer::open("bad", &write_bad(dir.path()), dir.path(), ScriptAccess::default()).is_err());
    }

    fn write_bad(dir: &Path) -> PathBuf {
        let bad = dir.join("bad.js");
        std::fs::write(&bad, r#"export default { capabilities: ["root"], tools: {} };"#).expect("server");
        bad
    }

    #[test]
    fn a_javascript_server_that_never_ends_is_stopped() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("loop.js");
        std::fs::write(&file, "export default { tools: { spin: { run: () => { for (;;) {} } } } };").expect("server");
        let server = ScriptServer::open("loop", &file, dir.path(), ScriptAccess::default())
            .expect("open")
            .busy_for(std::time::Duration::from_millis(100));
        let call =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "spin", "arguments": {} } });
        let answer = server.handle(&call).expect("answer");
        assert_eq!(answer["result"]["isError"], true);
        assert!(
            answer["result"]["content"][0]["text"].as_str().is_some_and(|t| t.contains("running time")),
            "{answer}"
        );
    }

    #[test]
    fn a_javascript_server_keeps_to_the_scripts_settings() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("notes.txt"), "kept").expect("notes");
        let file = dir.path().join("files.js");
        std::fs::write(
            &file,
            r#"export default { capabilities: ["readFile"], tools: { read: { run: (input, ctx) => ctx.readFile("notes.txt") } } };"#,
        )
        .expect("server");
        let call =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read", "arguments": {} } });
        let open = ScriptServer::open("files", &file, dir.path(), ScriptAccess::default()).expect("open");
        assert_eq!(open.handle(&call).expect("answer")["result"]["content"][0]["text"], "kept");
        let closed = ScriptAccess { files: false, ..ScriptAccess::default() };
        let refused =
            ScriptServer::open("files", &file, dir.path(), closed).expect("open").handle(&call).expect("answer");
        assert_eq!(refused["result"]["isError"], true);
        assert!(
            refused["result"]["content"][0]["text"].as_str().is_some_and(|t| t.contains("scripts.files")),
            "{refused}"
        );
    }

    fn listed_and_ran(file: &Path) -> (Value, Value) {
        let dir = file.parent().expect("dir");
        let server = ScriptServer::open("zz", file, dir, ScriptAccess::default()).expect("open");
        let listed = server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).expect("answer");
        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "say", "arguments": {} } });
        let ran = server.handle(&call).expect("answer");
        (listed["result"]["tools"][0]["description"].clone(), ran["result"]["content"][0]["text"].clone())
    }

    fn server(import: &str, said: &str) -> String {
        format!("{import}\nexport default {{ tools: {{ say: {{ description: {said}, run: () => {said} }} }} }};\n")
    }

    #[test]
    fn a_javascript_server_imports_a_helper_of_the_sdk_and_one_of_its_own() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("lib.js"), "export const loud = (text) => text.toUpperCase();\n").expect("lib");
        let file = dir.path().join("zz.js");
        let source = server("import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"./lib.js\";", "loud(slugOf(\"A B\"))");
        std::fs::write(&file, source).expect("server");
        assert_eq!(listed_and_ran(&file), (json!("A-B"), json!("A-B")));
    }

    #[test]
    fn a_javascript_server_importing_a_retired_path_and_a_moved_name_runs_through_both() {
        let folder = tempfile::tempdir().expect("folder");
        let table = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;
        std::fs::write(folder.path().join(content::retired::TABLE), table).expect("table");
        std::fs::create_dir_all(folder.path().join("sdk/zz")).expect("sdk");
        std::fs::write(folder.path().join("sdk/zz/old.js"), "export const kept = \"kept\";\n").expect("old");
        std::fs::write(folder.path().join("sdk/zz/new.js"), "export const moved = \"moved\";\n").expect("new");
        assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("zz.js");
        let imports = "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";";
        std::fs::write(&file, server(imports, "slugOf(\"A B\") + moved + kept")).expect("server");
        assert_eq!(listed_and_ran(&file), (json!("a-bmovedkept"), json!("a-bmovedkept")));
    }
}
