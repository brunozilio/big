use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::{Run, Session, run};
use crate::tools::Workspace;
use crate::tools::builtin::shell::follow::{self, Follow};

fn told(said: &Value) -> Option<String> {
    let text = said.as_str().or_else(|| said["note"].as_str())?;
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn followed(workspace: &Workspace, plugin: &str, said: &Value) -> Option<String> {
    let asked = said.get("run").filter(|asked| !asked.is_null())?;
    let run = Follow::read(asked, &workspace.cwd)
        .inspect_err(|error| tracing::warn!(plugin, %error, "a plugin asked for a run that cannot start"))
        .ok()?;
    let started = follow::start(workspace, &run);
    (!started.is_empty()).then(|| format!("<started>{started}</started>"))
}

pub(super) fn notes(workspace: &Workspace, session: &Session, path: &Path, before: &str, after: &str) -> String {
    let file = crate::tools::shown(path, workspace);
    let event = json!({ "path": path.display().to_string(), "file": file, "before": before, "after": after });
    let mut notes = String::new();
    for plugin in &session.plugins {
        let Some(limit) = plugin.after_write else { continue };
        let started = Instant::now();
        let arguments = [event.clone()];
        let ran = run(workspace, session, &Run { plugin, export: "afterWrite", arguments: &arguments, limit });
        tracing::debug!(plugin = plugin.name, elapsed = ?started.elapsed(), "a plugin looked at a written file");
        match ran {
            Ok(said) => {
                for text in [told(&said), followed(workspace, &plugin.name, &said)].into_iter().flatten() {
                    notes.push_str("\n\n");
                    notes.push_str(&text);
                }
            }
            Err(error) => tracing::debug!(plugin = plugin.name, %error, "a plugin said nothing about a written file"),
        }
    }
    notes
}
