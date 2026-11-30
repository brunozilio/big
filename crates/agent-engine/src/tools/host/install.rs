use std::time::Duration;

use processes::{Asked, Change};
use serde_json::Value;

use super::Reach;

pub const SPACE: &str = "install";

const MOST_WAIT: Duration = Duration::from_secs(10 * 60);

pub fn call(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    let session = reach.workspace.services.plugins.as_ref().ok_or("installs are not available here")?;
    let installs = session.host.installs.as_ref().ok_or("this host keeps no plugin data, so nothing is installed")?;
    let plugin = reach.fence.owner().installing(arguments.get("plugin").and_then(Value::as_str))?;
    let consent = |change: Change, named: &str| match change {
        Change::Install => reach.fence.installs(plugin, named),
        Change::Remove => reach.fence.removes(plugin, named),
    };
    let asked = Asked { plugin, consent: &consent, wait: reach.bounded(MOST_WAIT), stop: &reach.workspace.stop };
    processes::install_call(installs, name, arguments, &asked)
}
