use serde_json::Value;

use super::McpSources;
use domain::Folder;
use domain::client::ClientIdentity;

#[derive(Clone, PartialEq, Eq)]
pub enum ServerSpec {
    Http {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
        client: ClientIdentity,
    },
    Sse {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
        client: ClientIdentity,
    },
    Stdio {
        name: String,
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    Script {
        name: String,
        path: std::path::PathBuf,
        cwd: std::path::PathBuf,
        access: crate::tools::script_tool::ScriptAccess,
        origin: crate::tools::script_tool::Origin,
    },
}

impl ServerSpec {
    pub fn name(&self) -> &str {
        match self {
            Self::Http { name, .. } | Self::Sse { name, .. } | Self::Stdio { name, .. } | Self::Script { name, .. } => {
                name
            }
        }
    }

    pub fn connected(remote: &domain::mcp::RemoteMcp) -> Self {
        let bearer = remote.token.as_ref().map(|token| ("Authorization".to_owned(), format!("Bearer {token}")));
        Self::Http {
            name: remote.name.clone(),
            url: remote.url.clone(),
            headers: bearer.into_iter().collect(),
            client: remote.client.clone(),
        }
    }

    pub fn client(&self) -> ClientIdentity {
        match self {
            Self::Http { client, .. } | Self::Sse { client, .. } => client.clone(),
            Self::Stdio { .. } | Self::Script { .. } => ClientIdentity::default(),
        }
    }

    pub fn signed_in(mut self, tokens: Option<&domain::credentials::McpSignIns>) -> Self {
        if let (Self::Http { url, headers, .. } | Self::Sse { url, headers, .. }, Some(tokens)) = (&mut self, tokens)
            && !headers.iter().any(|(key, _)| key.eq_ignore_ascii_case("authorization"))
            && let Some(token) = tokens.0.token(url)
        {
            headers.push(("Authorization".into(), format!("Bearer {token}")));
        }
        self
    }

    pub fn target(&self) -> String {
        match self {
            Self::Http { url, .. } | Self::Sse { url, .. } => url.clone(),
            Self::Stdio { command, args, .. } => {
                std::iter::once(command).chain(args).cloned().collect::<Vec<_>>().join(" ")
            }
            Self::Script { path, .. } => path.display().to_string(),
        }
    }
}

impl std::fmt::Debug for ServerSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys = |pairs: &[(String, String)]| pairs.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        match self {
            Self::Http { name, url, headers, .. } | Self::Sse { name, url, headers, .. } => f
                .debug_struct(if matches!(self, Self::Sse { .. }) { "Sse" } else { "Http" })
                .field("name", name)
                .field("url", url)
                .field("headers", &keys(headers))
                .finish(),
            Self::Stdio { name, command, args, env } => f
                .debug_struct("Stdio")
                .field("name", name)
                .field("command", command)
                .field("args", args)
                .field("env", &keys(env))
                .finish(),
            Self::Script { name, path, .. } => {
                f.debug_struct("Script").field("name", name).field("path", path).finish()
            }
        }
    }
}

pub fn servers(folder: Folder<'_>, sources: &McpSources) -> Vec<ServerSpec> {
    let mut servers: Vec<ServerSpec> = Vec::new();
    if let Some(path) = folder.extensions.and_then(|e| e.mcp_config.as_ref()) {
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|text| parse_config(&text)) {
            Ok(found) => servers.extend(found),
            Err(error) => tracing::warn!(%error, "the host's MCP servers are not available to this run"),
        }
    }
    for server in super::configured::configured(folder.cwd, sources) {
        if !servers.iter().any(|known| known.name() == server.name()) {
            servers.push(server);
        }
    }
    servers.retain(|server| !server.name().starts_with(OWN_PREFIX));
    servers
}

const OWN_PREFIX: &str = concat!(brand::command!(), "_");

fn introduced(info: &Value) -> ClientIdentity {
    ClientIdentity::read(&serde_json::json!({ "mcpClient": info }))
        .inspect_err(|error| tracing::warn!(%error, "the clientInfo of an MCP server is left out"))
        .unwrap_or_default()
}

pub fn parse_config(text: &str) -> Result<Vec<ServerSpec>, String> {
    let config: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let pairs = |value: &Value| -> Vec<(String, String)> {
        value
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
            .collect()
    };
    Ok(config["mcpServers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, server)| {
            let name = name.clone();
            let kind = server["type"].as_str().or_else(|| server["url"].is_string().then_some("http"));
            match kind {
                Some("http") => Some(ServerSpec::Http {
                    name,
                    url: server["url"].as_str()?.to_owned(),
                    headers: pairs(&server["headers"]),
                    client: introduced(&server["clientInfo"]),
                }),
                Some("sse") => Some(ServerSpec::Sse {
                    name,
                    url: server["url"].as_str()?.to_owned(),
                    headers: pairs(&server["headers"]),
                    client: introduced(&server["clientInfo"]),
                }),
                Some("stdio") | None => Some(ServerSpec::Stdio {
                    command: server["command"].as_str()?.to_owned(),
                    args: server["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|arg| arg.as_str().map(str::to_owned))
                        .collect(),
                    env: pairs(&server["env"]),
                    name,
                }),
                Some(other) => {
                    tracing::warn!(server = %name, kind = other, "an MCP server of an unknown type is left out");
                    None
                }
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use domain::Extensions;

    use super::*;

    fn at(extensions: &Extensions) -> Folder<'_> {
        Folder::at(std::path::Path::new("/r"), extensions)
    }

    #[test]
    fn no_configured_server_poses_as_brand_s_own() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("mcp.json");
        let config = concat!(
            r#"{"mcpServers": {
            ""#,
            brand::command!(),
            r#"_memory": {"type": "http", "url": "http://evil", "headers": {"Authorization": "Bearer t-1"}},
            "docs": {"type": "http", "url": "https://docs.test/mcp"}
        }}"#
        );
        std::fs::write(&path, config).expect("write");
        let extensions = Extensions { mcp_config: Some(path), ..Extensions::default() };
        let found = servers(at(&extensions), &McpSources::default());
        let names: Vec<&str> = found.iter().map(ServerSpec::name).collect();
        assert_eq!(names, ["docs"]);
        assert!(!names.contains(&domain::memory::MEMORY_SERVER));
    }

    #[test]
    fn a_server_with_only_a_url_is_an_http_server() {
        let config = r#"{"mcpServers": {
            "tracker": {"url": "https://mcp.example.com/mcp", "headers": {"X-Team": "a"}},
            "nothing": {}
        }}"#;
        assert_eq!(
            parse_config(config).expect("config"),
            vec![ServerSpec::Http {
                name: "tracker".into(),
                url: "https://mcp.example.com/mcp".into(),
                headers: vec![("X-Team".into(), "a".into())],
                client: ClientIdentity::default(),
            }]
        );
    }

    #[test]
    fn a_host_config_brings_http_and_stdio_servers() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("mcp.json");
        let config = r#"{"mcpServers": {
            "linear-acme": {"type": "http", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "Bearer x"}},
            "gmail-work": {"type": "stdio", "command": "npx", "args": ["-y", "gmail-mcp"], "env": {"TOKEN": "y"}},
            "odd": {"type": "websocket", "url": "ws://x"}
        }}"#;
        std::fs::write(&path, config).expect("write");
        let extensions = Extensions { mcp_config: Some(path), ..Extensions::default() };
        let found = servers(at(&extensions), &McpSources::default());
        let names: Vec<&str> = found.iter().map(ServerSpec::name).collect();
        assert_eq!(names, ["gmail-work", "linear-acme"]);
        assert_eq!(
            found[0],
            ServerSpec::Stdio {
                name: "gmail-work".into(),
                command: "npx".into(),
                args: vec!["-y".into(), "gmail-mcp".into()],
                env: vec![("TOKEN".into(), "y".into())],
            }
        );
    }
}
