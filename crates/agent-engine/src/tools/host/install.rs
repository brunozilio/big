use std::time::Duration;

use processes::{InstallStatus, Step, Wanted};
use serde_json::{Value, json};

use super::{Reach, text};

pub const SPACE: &str = "install";

const MOST_WAIT: Duration = Duration::from_secs(10 * 60);

pub fn call(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    let session = reach.workspace.services.plugins.as_ref().ok_or("installs are not available here")?;
    let installs = session.host.installs.as_ref().ok_or("this host keeps no plugin data, so nothing is installed")?;
    let wanted = Wanted { plugin: text(arguments, "plugin")?, name: text(arguments, "name")?, program: text(arguments, "program")? };
    match name {
        "status" => installs.status(&wanted).map(|status| shown(&status)),
        "run" => {
            let steps: Vec<Step> = serde_json::from_value(arguments.get("steps").cloned().unwrap_or(Value::Null))
                .map_err(|error| format!("the install steps: {error}"))?;
            let asked = arguments.get("waitMs").and_then(Value::as_u64).map_or(MOST_WAIT, Duration::from_millis);
            let allowed = reach.fence.installs(wanted.plugin, wanted.name);
            let ran = installs.run(&wanted, steps, allowed, reach.bounded(asked), &reach.workspace.stop)?;
            Ok(shown(&ran))
        }
        other => Err(format!("ctx.{SPACE}.{other} is not a function")),
    }
}

fn shown(status: &InstallStatus) -> Value {
    let mut shown = processes::stated(&status.state);
    shown["program"] = json!(status.program.display().to_string());
    shown["received"] = json!(status.received);
    shown["total"] = json!(status.total);
    shown
}
