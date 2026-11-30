pub mod channel;
pub mod channel_names;
pub mod channel_relay;
#[cfg(all(test, unix))]
mod channel_relay_tests;
mod configured;
mod error;
pub mod extras;
mod http;
mod http_listen;
mod local;
pub mod devices;
mod pool;
mod script_server;
mod servers;
mod sse;
mod sse_listen;
mod stdio;
mod tool;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use domain::PromptRequest;
use domain::client::ClientIdentity;
use serde_json::{Value, json};

pub use self::configured::{McpSources, list, listing, project_config, sources};
pub use self::error::McpError;
pub use self::http::{HttpTransport, parse};
pub use self::local::LocalTransport;
pub use self::pool::McpPool;
pub use self::script_server::{Extra, ScriptServer};
pub use self::servers::{ServerSpec, parse_config, servers};
pub use self::stdio::StdioTransport;
#[doc(hidden)]
pub use self::tool::outcome;
pub use self::tool::{McpTool, remote_effects, summary_of};
use crate::model::ToolSpec;
use crate::model::http::Http;
use crate::tools::{Outcome, Tool};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(600);
pub(crate) const MESSAGE_AT_MOST: usize = 16 * 1024 * 1024;

pub type Listener = Arc<dyn Fn(&str, &Value) + Send + Sync>;

pub const TOOLS_CHANGED: &str = "notifications/tools/list_changed";
pub use domain::mcp::TRACEPARENT;

#[derive(Debug, Default)]
pub struct ToolsChanged(std::sync::atomic::AtomicBool);

impl ToolsChanged {
    pub fn heard(&self, method: &str) {
        if method == TOOLS_CHANGED {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    pub fn taken(&self) -> bool {
        self.0.swap(false, Ordering::Relaxed)
    }
}

pub trait Transport: Send + Sync {
    fn request(&self, message: &Value) -> Result<Value, McpError>;
    fn request_stopped(&self, message: &Value, stop: &platform::Stop) -> Result<Value, McpError> {
        if stop.is_stopped() {
            return Err(McpError::Cancelled);
        }
        self.request(message)
    }
    fn notify(&self, message: &Value) -> Result<(), McpError>;
    fn notify_stopped(&self, message: &Value, stop: &platform::Stop) -> Result<(), McpError> {
        if stop.is_stopped() {
            return Err(McpError::Cancelled);
        }
        self.notify(message)
    }
    fn listen(&self) {}
    fn alive(&self) -> bool {
        true
    }
    fn close(&self) {}
    fn tools_changed(&self) -> bool {
        false
    }
    fn sites(&self, _tool: &str, _input: &Value) -> Option<Vec<Option<String>>> {
        None
    }
}

#[derive(Clone)]
struct Listed {
    name: String,
    spec: ToolSpec,
    marked_read_only: bool,
    annotations: Value,
    declared: Option<domain::operation::Declaration>,
}

pub struct McpServer {
    name: String,
    transport: Box<dyn Transport>,
    client: ClientIdentity,
    next: AtomicU64,
    capabilities: std::sync::Mutex<Value>,
    instructions: std::sync::Mutex<Option<String>>,
    listed: std::sync::Mutex<Option<Vec<Listed>>>,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer").field("name", &self.name).finish_non_exhaustive()
    }
}

impl McpServer {
    pub fn new(name: impl Into<String>, transport: Box<dyn Transport>) -> Self {
        Self {
            name: name.into(),
            transport,
            client: ClientIdentity::default(),
            next: AtomicU64::new(1),
            capabilities: std::sync::Mutex::default(),
            instructions: std::sync::Mutex::default(),
            listed: std::sync::Mutex::default(),
        }
    }

    pub fn open(spec: &ServerSpec, http: &Arc<dyn Http>) -> Result<Self, McpError> {
        Self::open_stopped(spec, http, &platform::Stop::new())
    }

    pub fn open_stopped(spec: &ServerSpec, http: &Arc<dyn Http>, stop: &platform::Stop) -> Result<Self, McpError> {
        Self::open_listening(spec, http, stop, None, None)
    }

    pub fn open_listening(
        spec: &ServerSpec,
        http: &Arc<dyn Http>,
        stop: &platform::Stop,
        listener: Option<Listener>,
        owner: Option<&str>,
    ) -> Result<Self, McpError> {
        if stop.load(Ordering::Relaxed) {
            return Err(McpError::Cancelled);
        }
        let transport: Box<dyn Transport> = match spec {
            ServerSpec::Http { name, url, headers, client } => {
                Box::new(HttpTransport::listening(name, url, &client.headers(headers), Arc::clone(http), listener))
            }
            ServerSpec::Sse { name, url, headers, client } => {
                let headers = client.headers(headers);
                Box::new(sse::SseTransport::connect(name, url, &headers, Arc::clone(http), stop.token(), listener)?)
            }
            ServerSpec::Script { path, cwd, access, origin, .. } => {
                let server = script_server::ScriptServer::open(spec.name(), path, cwd, *access)?.coming_from(*origin);
                Box::new(LocalTransport::new(Arc::new(server)))
            }
            ServerSpec::Stdio { name, command, args, env } => {
                Box::new(StdioTransport::spawn_listening(name, command, args, env, listener, owner)?)
            }
        };
        Ok(Self { client: spec.client(), ..Self::new(spec.name(), transport) })
    }

    fn rpc_stopped(&self, method: &str, params: Value, stop: &platform::Stop) -> Result<Value, McpError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let reply = self
            .transport
            .request_stopped(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), stop)?;
        if let Some(error) = reply.get("error") {
            let message = error["message"].as_str().unwrap_or("the call failed").to_owned();
            return Err(McpError::Answered { server: self.name.clone(), message });
        }
        Ok(reply["result"].clone())
    }

    pub fn tools(self: &Arc<Self>) -> Result<Vec<McpTool>, McpError> {
        self.tools_stopped(&platform::Stop::new())
    }
    pub fn tools_stopped(self: &Arc<Self>, stop: &platform::Stop) -> Result<Vec<McpTool>, McpError> {
        self.initialize_stopped(stop)?;
        self.listed_tools_stopped(stop)
    }

    pub fn initialize_stopped(&self, stop: &platform::Stop) -> Result<(), McpError> {
        let client = self.client.mcp_client();
        let started = std::time::Instant::now();
        let answer = self.rpc_stopped(
            "initialize",
            json!({ "protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "clientInfo": client }),
            stop,
        )?;
        if let Ok(mut capabilities) = self.capabilities.lock() {
            *capabilities = answer["capabilities"].clone();
        }
        if let Ok(mut instructions) = self.instructions.lock() {
            *instructions = answer["instructions"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned);
        }
        self.transport.notify_stopped(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), stop)?;
        self.transport.listen();
        let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        tracing::event!(target: "timing", tracing::Level::DEBUG, timing = "mcp.initialize", mcp.server = %self.name, duration_us, "timing");
        Ok(())
    }

    pub fn sites(&self, tool: &str, input: &Value) -> Option<Vec<Option<String>>> {
        self.transport.sites(tool, input)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn alive(&self) -> bool {
        self.transport.alive()
    }

    pub fn close(&self) {
        self.transport.close();
    }

    pub fn capabilities(&self) -> Value {
        self.capabilities.lock().map(|capabilities| capabilities.clone()).unwrap_or_default()
    }

    pub fn instructions(&self) -> Option<String> {
        self.instructions.lock().ok().and_then(|instructions| instructions.clone())
    }

    pub fn notify(&self, message: &Value) -> Result<(), McpError> {
        self.transport.notify(message)
    }

    pub fn offers(&self, capability: &str) -> bool {
        self.capabilities.lock().is_ok_and(|capabilities| capabilities.get(capability).is_some_and(Value::is_object))
    }

    pub fn ask(&self, method: &str, params: Value, stop: &platform::Stop) -> Result<Value, McpError> {
        self.rpc_stopped(method, params, stop)
    }

    pub fn listed_tools_stopped(self: &Arc<Self>, stop: &platform::Stop) -> Result<Vec<McpTool>, McpError> {
        let changed = self.transport.tools_changed();
        let kept = self.listed.lock().ok().and_then(|listed| listed.clone()).filter(|_| !changed);
        let listed = match kept {
            Some(listed) => listed,
            None => {
                let fetched = self.fetched_tools(stop)?;
                if let Ok(mut listed) = self.listed.lock() {
                    *listed = Some(fetched.clone());
                }
                fetched
            }
        };
        Ok(listed
            .into_iter()
            .map(|Listed { name, spec, marked_read_only, annotations, declared }| McpTool {
                server: Arc::clone(self),
                name,
                spec,
                marked_read_only,
                annotations,
                declared,
            })
            .collect())
    }

    fn declared(&self, tool: &Value) -> Option<domain::operation::Declaration> {
        if self.name != domain::mcp::connectors_server() {
            return None;
        }
        serde_json::from_value(tool["_meta"][domain::operation::META].clone()).ok()
    }

    fn fetched_tools(&self, stop: &platform::Stop) -> Result<Vec<Listed>, McpError> {
        let mut tools = Vec::new();
        let mut params = json!({});
        let mut cursors = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for _ in 0..100 {
            let listed = self.rpc_stopped("tools/list", params, stop)?;
            let page =
                listed["tools"].as_array().ok_or_else(|| format!("{} sent an invalid tools/list result", self.name))?;
            for tool in page {
                let name = tool["name"].as_str().filter(|s| !s.is_empty()).ok_or("MCP tool has no name")?.to_owned();
                if !names.insert(name.clone()) {
                    return Err("MCP catalog contains a duplicate tool name".into());
                }
                if tools.len() >= 10_000 {
                    return Err("MCP catalog exceeds the tool limit".into());
                }
                let spec = ToolSpec {
                    name: format!("mcp__{}__{name}", self.name),
                    description: tool["description"].as_str().unwrap_or_default().to_owned(),
                    schema: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({"type":"object"})),
                };
                let marked_read_only = tool["annotations"]["readOnlyHint"].as_bool() == Some(true);
                let declared = self.declared(tool);
                tools.push(Listed { name, spec, marked_read_only, annotations: tool["annotations"].clone(), declared });
            }
            match listed.get("nextCursor") {
                None | Some(Value::Null) => return Ok(tools),
                Some(Value::String(cursor)) => {
                    if !cursors.insert(cursor.clone()) {
                        return Err("MCP catalog repeated its pagination cursor".into());
                    }
                    params = json!({"cursor":cursor});
                }
                Some(_) => return Err("MCP catalog sent a non-string pagination cursor".into()),
            }
        }
        Err("MCP catalog exceeded the pagination limit".into())
    }

    fn call(&self, name: &str, arguments: &Value, stop: &platform::Stop, traceparent: Option<String>) -> Outcome {
        let arguments = if arguments.is_null() { json!({}) } else { arguments.clone() };
        let mut params = json!({ "name": name, "arguments": arguments });
        if let Some(traceparent) = traceparent {
            params["_meta"] = json!({ TRACEPARENT: traceparent });
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params });
        let answered = self.transport.request_stopped(&message, stop).and_then(|reply| match reply.get("error") {
            Some(error) => Err(McpError::Failed(error["message"].as_str().unwrap_or("MCP call failed").to_owned())),
            None => Ok(reply["result"].clone()),
        });
        match answered {
            Ok(result) => outcome(&result),
            Err(error) => Outcome::error(error.to_string()),
        }
    }
}

pub fn tools_stopped(
    request: &PromptRequest,
    sources: &McpSources,
    http: &Arc<dyn Http>,
    stop: &platform::Stop,
) -> Vec<Box<dyn Tool>> {
    tools_of(&connect_stopped(request, sources, http, stop), stop)
}

pub fn connect_stopped(
    request: &PromptRequest,
    sources: &McpSources,
    http: &Arc<dyn Http>,
    stop: &platform::Stop,
) -> Vec<Arc<McpServer>> {
    let mut connected = in_process(request, stop);
    let specs = wanted(request, sources);
    let specs: Vec<&ServerSpec> = specs.iter().collect();
    connected.extend(opened_all(&specs, http, stop, request.host.owner.as_deref()).into_iter().flatten());
    connected
}

pub const OPENED_TOGETHER: usize = 8;

fn opened_all(
    specs: &[&ServerSpec],
    http: &Arc<dyn Http>,
    stop: &platform::Stop,
    owner: Option<&str>,
) -> Vec<Option<Arc<McpServer>>> {
    let mut opened = Vec::with_capacity(specs.len());
    for batch in specs.chunks(OPENED_TOGETHER) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|spec| scope.spawn(move || ready(spec.name(), McpServer::open_listening(spec, http, stop, None, owner), stop)))
                .collect();
            opened.extend(handles.into_iter().map(|handle| handle.join().ok().flatten()));
        });
    }
    opened
}

fn ready(name: &str, server: Result<McpServer, McpError>, stop: &platform::Stop) -> Option<Arc<McpServer>> {
    server
        .and_then(|server| server.initialize_stopped(stop).map(|()| Arc::new(server)))
        .inspect_err(|error| tracing::warn!(%error, server = name, "an MCP server is not available to this run"))
        .ok()
}

fn in_process(request: &PromptRequest, stop: &platform::Stop) -> Vec<Arc<McpServer>> {
    request
        .host
        .credentials
        .mcp
        .iter()
        .take_while(|_| !stop.load(Ordering::Relaxed))
        .filter_map(|local| {
            let transport = Box::new(LocalTransport::new(Arc::clone(&local.endpoint)));
            ready(&local.name, Ok(McpServer::new(local.name.clone(), transport)), stop)
        })
        .collect()
}

fn wanted(request: &PromptRequest, sources: &McpSources) -> Vec<ServerSpec> {
    let credentials = &request.host.credentials;
    let mut specs: Vec<ServerSpec> = servers(request.folder(), sources)
        .into_iter()
        .filter(|spec| !credentials.mcp.iter().any(|local| local.name == spec.name()))
        .map(|spec| spec.signed_in(credentials.mcp_tokens.as_ref()))
        .collect();
    for remote in &credentials.remote_mcp {
        let taken = specs.iter().any(|spec| spec.name() == remote.name)
            || credentials.mcp.iter().any(|local| local.name == remote.name);
        if !taken && domain::mcp_config::is_free_name(&remote.name) {
            specs.push(ServerSpec::connected(remote));
        }
    }
    specs
}

pub fn tools_of(servers: &[Arc<McpServer>], stop: &platform::Stop) -> Vec<Box<dyn Tool>> {
    let mut tools: Vec<Box<dyn Tool>> = servers
        .iter()
        .flat_map(|server| {
            server.listed_tools_stopped(stop).unwrap_or_else(|error| {
                tracing::warn!(%error, server = server.name(), "an MCP server's tools are not available to this run");
                Vec::new()
            })
        })
        .map(|tool| Box::new(tool) as Box<dyn Tool>)
        .collect();
    tools.extend(extras::resource_tools(servers));
    tools
}

#[cfg(test)]
mod tests;
