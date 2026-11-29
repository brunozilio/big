use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::{Host, Plugin, Run, Session, run};
use crate::tools::Workspace;

const START: Duration = Duration::from_secs(5);

pub fn equip(host: &Host, settings: &[(String, Value, bool)], workspace: &mut Workspace) {
    let plugins = super::declared();
    if plugins.is_empty() {
        return;
    }
    let mut session =
        Session { host: host.clone(), plugins, settings: settings.to_vec(), ..Session::default() };
    let starting: Vec<Plugin> = session.plugins.iter().filter(|plugin| plugin.starts).cloned().collect();
    for plugin in &starting {
        workspace.services.plugins = Some(Arc::new(session.clone()));
        let started = run(workspace, &session, &Run { plugin, export: "sessionStart", arguments: &[], limit: START });
        match started {
            Ok(value) => absorb(&mut session, plugin, &value),
            Err(error) => tracing::warn!(plugin = plugin.name, %error, "a plugin did not start for the session"),
        }
    }
    workspace.services.plugins = Some(Arc::new(session));
}

pub(super) fn absorb(session: &mut Session, plugin: &Plugin, value: &Value) {
    if let Some(facts) = value.get("facts").filter(|facts| !facts.is_null()) {
        session.facts.insert(plugin.name.clone(), facts.clone());
    }
    let lines = value.get("environment").and_then(Value::as_array).into_iter().flatten();
    let lines = lines.filter_map(Value::as_str).map(str::trim).filter(|line| !line.is_empty() && !line.contains('\n'));
    session.lines.extend(lines.map(str::to_owned));
}
