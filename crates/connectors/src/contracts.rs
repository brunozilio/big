use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::descriptor::ActionSpec;

pub const MCP: &str = "mcp";

pub const CODE: &str = "code";

pub mod code {
    pub const GIT_CREDENTIALS: &str = "code.git_credentials";
}

pub const OPTIONS: &str = "options";

pub fn options_of(capability: &str) -> String {
    format!("{capability}.{OPTIONS}")
}

pub const LEASE: &str = "lease";
pub const LEASE_CALLBACK: &str = "lease_callback";

pub fn lease_of(capability: &str) -> String {
    format!("{capability}.{LEASE}")
}

pub fn callback_of(capability: &str) -> String {
    format!("{capability}.{LEASE_CALLBACK}")
}

pub const GIT_CREDENTIALS: &str = "git_credentials";

pub fn git_credentials_of(capability: &str) -> String {
    format!("{capability}.{GIT_CREDENTIALS}")
}

const GIT_HOSTS: &str = "gitHosts";

static HOSTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub fn git_hosts() -> &'static [String] {
    HOSTS.get_or_init(|| {
        let listed = sdk(content::folder().as_deref(), GIT_HOSTS, &[]).unwrap_or_default();
        let names = listed.as_array().map(Vec::as_slice).unwrap_or_default();
        names.iter().filter_map(Value::as_str).filter(|name| !name.is_empty()).map(str::to_owned).collect()
    })
}

pub fn is_git_host(capability: &str) -> bool {
    git_hosts().iter().any(|host| host == capability)
}

pub fn is_host_secret(action: &str) -> bool {
    let named = |name: &str| action.split_once('.').is_some_and(|(capability, rest)| !capability.is_empty() && rest == name);
    is_git_credentials(action) || named(LEASE) || named(LEASE_CALLBACK)
}

pub fn is_git_credentials(action: &str) -> bool {
    action.split_once('.').is_some_and(|(capability, name)| !capability.is_empty() && name == GIT_CREDENTIALS)
}

pub mod mcp {
    pub const TOOLS: &str = "mcp.tools";
    pub const URL: &str = "url";
}

pub const CATALOG: &str = "sdk/connectors/contracts.ts";

pub(crate) fn sdk(root: Option<&Path>, export: &str, arguments: &[Value]) -> Result<Value, String> {
    let mine = content::user_text(root, CATALOG)
        .and_then(|source| content::modules_with(root, CATALOG, &source).ok())
        .filter(|(entry, modules)| script::exports_in(modules, entry, export));
    let builtin = || -> Result<(String, Vec<(String, String)>), String> {
        let source = content::builtin_text(CATALOG).ok_or_else(|| format!("{CATALOG} is missing"))?;
        content::modules_with(None, CATALOG, &source)
    };
    let (entry, modules) = match mine {
        Some(found) => found,
        None => builtin()?,
    };
    let host: Arc<dyn script::Host> = Arc::new(crate::scripted::Local);
    let stop = Arc::new(AtomicBool::new(false));
    let limit = script::Limit::Busy(script::MOST_BUSY);
    script::run_modules_in(&modules, &entry, export, arguments, &Value::Null, host, stop, limit)
}

pub fn actions_of(capability: &str) -> Vec<ActionSpec> {
    let listed = sdk(content::folder().as_deref(), capability, &[])
        .and_then(|listed| serde_json::from_value(listed).map_err(|error| error.to_string()));
    listed.unwrap_or_else(|error| {
        tracing::error!(%error, capability, "the action catalog of the sdk does not read");
        Vec::new()
    })
}

pub fn mcp() -> Vec<ActionSpec> {
    actions_of(MCP)
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn every_listed_action_is_named_after_its_capability() {
        let actions = mcp();
        assert!(!actions.is_empty());
        for action in actions {
            assert_eq!(action.capability().map(|c| c.0), Some(MCP.to_owned()), "{}", action.name);
            assert_eq!(action.input_schema["type"], "object");
        }
        assert!(actions_of("not-declared-anywhere").is_empty());
    }

    #[test]
    fn git_credentials_are_asked_of_any_capability_that_declares_them() {
        assert_eq!(git_credentials_of("host"), "host.git_credentials");
        assert!(is_git_credentials("host.git_credentials"));
        assert!(!is_git_credentials(".git_credentials"));
        assert!(!is_git_credentials("host.other"));
        assert!(is_host_secret("vault.lease") && is_host_secret("vault.lease_callback") && !is_host_secret("vault.read"));
    }
}
