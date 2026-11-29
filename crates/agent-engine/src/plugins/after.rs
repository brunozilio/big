use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::{Run, Session, run};
use crate::tools::Workspace;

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
            Ok(Value::String(text)) if !text.trim().is_empty() => {
                notes.push_str("\n\n");
                notes.push_str(&text);
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(plugin = plugin.name, %error, "a plugin said nothing about a written file"),
        }
    }
    notes
}
