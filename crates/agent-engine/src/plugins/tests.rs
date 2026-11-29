use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::tools::host::{Fence, Reach};
use crate::tools::{Effect, Workspace};

const STARTING: &str = r#"export const spec = {
  name: "echoes",
  settings: [{ key: "echoServers", description: "Echo servers by name.", schema: { type: "object" } }],
};
export function sessionStart(ctx) {
  const layers = ctx.settings.echoServers;
  const named = layers.flatMap((layer) => Object.keys(layer.value)).sort();
  return {
    facts: { servers: named, data: typeof ctx.data === "string", os: ctx.os },
    environment: [`Echo servers: ${named.join(", ")}`, "", "two\nlines"],
  };
}
"#;

const SLOW: &str = r#"export const spec = { name: "slow", afterWrite: { timeoutSeconds: 0.3 } };
export function afterWrite(event, ctx) {
  ctx.process.waitFor({ key: "nothing", method: "never", match: {}, waitMs: 60000 });
  while (true) {}
}
"#;

const QUICK: &str = r#"export const spec = { name: "quick", afterWrite: { timeoutSeconds: 2 } };
export function afterWrite(event) { return `seen ${event.file}`; }
"#;

fn workspace_with(session: Session) -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().expect("dir");
    let mut workspace = Workspace::new(dir.path());
    workspace.services.plugins = Some(Arc::new(session));
    (dir, workspace)
}

#[test]
fn a_plugin_starts_with_its_settings_layers_and_says_its_facts_and_lines() {
    let data = tempfile::tempdir().expect("data");
    let mut session = session_of(Host::with_data(data.path().into()), &[("plugins/echoes.ts", STARTING)]);
    session.settings = vec![
        ("echoServers".into(), json!({ "alpha": {} }), true),
        ("other".into(), json!({ "x": {} }), true),
        ("echoServers".into(), json!({ "beta": {} }), false),
    ];
    let plugin = &session.plugins[0];
    assert_eq!(plugin.sections[0].key, "echoServers");
    let (_dir, workspace) = workspace_with(session.clone());
    let data_for = session.data_for(plugin, &workspace);
    assert_eq!(
        data_for["settings"],
        json!({ "echoServers": [{ "value": { "alpha": {} }, "owners": true }, { "value": { "beta": {} }, "owners": false }] })
    );
    assert!(data.path().join("echoes").is_dir(), "the plugin's data folder is made");
    let ran = run(
        &workspace,
        &session,
        &Run { plugin, export: "sessionStart", arguments: &[], limit: Duration::from_secs(5) },
    );
    let facts = ran.expect("started");
    assert_eq!(facts["facts"], json!({ "servers": ["alpha", "beta"], "data": true, "os": std::env::consts::OS }));
}

#[test]
fn what_a_session_start_returns_becomes_facts_and_single_lines() {
    let mut session = session_of(Host::default(), &[("plugins/echoes.ts", STARTING)]);
    let plugin = session.plugins[0].clone();
    let said =
        json!({ "facts": { "servers": ["alpha"] }, "environment": ["Echo servers: alpha", "", "two\nlines", 3] });
    start::absorb(&mut session, &plugin, &said);
    assert_eq!(session.lines, ["Echo servers: alpha"]);
    assert_eq!(session.facts(), json!({ "echoes": { "servers": ["alpha"] } }));
    let (_dir, workspace) = workspace_with(session);
    assert_eq!(crate::tools::script_tool::plugin_facts(&workspace), json!({ "echoes": { "servers": ["alpha"] } }));
}

#[test]
fn a_plugin_that_overstays_after_a_write_is_cut_at_its_timeout_and_the_others_still_speak() {
    let session = session_of(Host::default(), &[("plugins/slow.ts", SLOW), ("plugins/quick.ts", QUICK)]);
    let (dir, workspace) = workspace_with(session);
    let file = dir.path().join("a.txt");
    let started = Instant::now();
    let notes = workspace.plugin_notes(&file, "", "x");
    let took = started.elapsed();
    assert_eq!(notes, "\n\nseen a.txt");
    assert!(took < Duration::from_secs(5), "the slow plugin held the write for {took:?}");
    assert!(took >= Duration::from_millis(250), "the slow plugin was given its time: {took:?}");
    let without = Workspace::new(dir.path());
    assert_eq!(without.plugin_notes(&file, "", "x"), "");
}

const ECHO: &str = r#"while IFS= read -r line; do
  case "$line" in *'"id":'*) ;; *) continue ;; esac
  id=${line#*\"id\":}; id=${id%%,*}
  params=${line#*\"params\":}; params=${params%\}}
  printf '{"jsonrpc":"2.0","method":"said","params":{"uri":"u","version":%s}}\n' "$id"
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$params"
done
"#;

#[cfg(unix)]
#[test]
fn a_tool_drives_a_long_lived_process_whose_key_is_its_session_s_unless_shared() {
    let (dir, mut workspace) = workspace_with(Session::default());
    std::fs::write(dir.path().join("echo.sh"), ECHO).expect("echo");
    let reach = |workspace: &Workspace, call: &str, arguments: Value| {
        let reach = Reach { workspace, fence: Fence::of(&[]), streams: None, deadline: None };
        crate::tools::host::call(&reach, call, &arguments)
    };
    let options = json!({
        "key": "echo", "command": "/bin/sh", "args": ["echo.sh"], "cwd": ".", "framing": "lines",
        "keep": [{ "method": "said", "by": "uri" }]
    });
    let started = reach(&workspace, "process.start", options.clone()).expect("started");
    assert_eq!((started["state"].as_str(), started["started"].as_bool()), (Some("running"), Some(true)));
    let asked = json!({ "key": "echo", "method": "echo", "params": { "a": 1 } });
    assert_eq!(reach(&workspace, "process.request", asked.clone()), Ok(json!({ "result": { "a": 1 } })));
    let waited = reach(
        &workspace,
        "process.waitFor",
        json!({ "key": "echo", "method": "said", "match": { "uri": "u" }, "atLeast": { "version": 1 }, "waitMs": 5000 }),
    );
    assert_eq!(waited, Ok(json!({ "uri": "u", "version": 1 })));
    reach(&workspace, "process.setState", json!({ "key": "echo", "value": { "open": 1 } })).expect("kept");
    assert_eq!(reach(&workspace, "process.state", json!({ "key": "echo" })), Ok(json!({ "open": 1 })));
    assert_eq!(reach(&workspace, "process.status", json!({ "key": "echo" })), Ok(json!("running")));
    let mut other = Workspace::new(dir.path());
    other.services.plugins.clone_from(&workspace.services.plugins);
    let stranger = reach(&other, "process.request", asked.clone()).expect("answered");
    assert_eq!(stranger["busy"], false, "another session does not reach this one's process: {stranger}");
    let mut shared = options;
    shared["shared"] = json!(true);
    shared["key"] = json!("everyone");
    reach(&workspace, "process.start", shared).expect("shared");
    let everyone = json!({ "key": "everyone", "method": "echo", "params": 2 });
    assert_eq!(reach(&other, "process.request", everyone), Ok(json!({ "result": 2 })));
    reach(&workspace, "process.stop", json!({ "key": "echo" })).expect("stopped");
    assert_eq!(reach(&workspace, "process.status", json!({ "key": "echo" })), Ok(json!("absent")));
    workspace.services.plugins = None;
    assert!(reach(&workspace, "process.start", json!({ "key": "x", "command": "sh", "cwd": "." })).is_err());
}

#[test]
fn a_process_wait_never_outlasts_the_deadline_of_the_call() {
    let (_dir, workspace) = workspace_with(Session::default());
    let reach = Reach { workspace: &workspace, fence: Fence::of(&[]), streams: None, deadline: Some(Instant::now()) };
    assert_eq!(reach.bounded(Duration::from_secs(60)), Duration::ZERO);
    let free = Reach { deadline: None, ..reach };
    assert_eq!(free.bounded(Duration::from_secs(60)), Duration::from_secs(60));
}

#[test]
fn an_install_runs_only_under_the_install_effect_the_call_was_allowed() {
    let data = tempfile::tempdir().expect("data");
    let (_dir, workspace) = workspace_with(session_of(Host::with_data(data.path().into()), &[]));
    let run = json!({ "plugin": "echoes", "name": "alpha", "program": "bin/alpha", "steps": [], "waitMs": 1000 });
    let bare = Reach { workspace: &workspace, fence: Fence::of(&[]), streams: None, deadline: None };
    let refused = crate::tools::host::call(&bare, "install.run", &run).expect_err("not allowed");
    assert!(refused.contains("not approved"), "{refused}");
    let effects = [Effect::Install { plugin: "echoes".into(), name: "alpha".into(), what: "install alpha".into() }];
    let allowed = Reach { fence: Fence::of(&effects), ..bare };
    let ran = crate::tools::host::call(&allowed, "install.run", &run).expect("ran");
    assert_eq!(ran["state"], "failed", "no steps make no program: {ran}");
    let status = json!({ "plugin": "echoes", "name": "alpha", "program": "bin/alpha" });
    assert_eq!(crate::tools::host::call(&bare, "install.status", &status).expect("status")["state"], "failed");
}

#[test]
fn an_install_effect_is_dropped_when_what_it_installs_is_already_there() {
    let data = tempfile::tempdir().expect("data");
    let (_dir, workspace) = workspace_with(session_of(Host::with_data(data.path().into()), &[]));
    let effect = |unless: Value| {
        let declared =
            json!([{ "install": { "plugin": "echoes", "name": "alpha", "what": "install alpha", "unless": unless } }]);
        crate::tools::contract::effects(&declared, &workspace).expect("effects")
    };
    let wanted = [Effect::Install { plugin: "echoes".into(), name: "alpha".into(), what: "install alpha".into() }];
    assert_eq!(effect(json!({ "commands": ["no-such-program-here"], "files": ["alpha/bin/alpha"] })), wanted);
    assert!(effect(json!({ "commands": ["sh"] })).is_empty(), "on PATH");
    std::fs::create_dir_all(data.path().join("echoes/alpha/bin")).expect("dir");
    std::fs::write(data.path().join("echoes/alpha/bin/alpha"), "").expect("program");
    assert!(effect(json!({ "files": ["alpha/bin/alpha"] })).is_empty(), "installed");
    assert_eq!(effect(Value::Null), wanted);
    let broken = json!([{ "install": { "plugin": "echoes" } }]);
    assert!(crate::tools::contract::effects(&broken, &workspace).is_err());
}

#[test]
fn a_section_a_plugin_declares_is_checked_like_the_app_s_own_settings() {
    let section =
        Section { key: "echoServers".into(), description: "Echo servers.".into(), schema: json!({ "type": "object" }) };
    let taken = Section { key: "hooks".into(), description: String::new(), schema: json!({ "type": "string" }) };
    let schema = crate::config_schema::settings_with(&[section, taken]);
    assert_eq!(schema["properties"]["echoServers"], json!({ "type": "object", "description": "Echo servers." }));
    assert_ne!(schema["properties"]["hooks"]["type"], "string", "a plugin does not take the app's keys");
    assert!(crate::config_schema::settings()["properties"].get("echoServers").is_none());
}

#[test]
fn a_plugin_without_a_plain_name_does_not_load_and_its_after_write_time_is_capped() {
    assert!(read("plugins/x.ts", r#"export const spec = { name: "../x" };"#.into()).is_err());
    let long = r#"export const spec = { name: "long", afterWrite: { timeoutSeconds: 900 } };
export function afterWrite() { return null; }"#;
    assert_eq!(read("plugins/long.ts", long.into()).expect("read").after_write, Some(MOST_AFTER));
    assert!(top_level("plugins/a.ts") && !top_level("plugins/a/b.ts") && !top_level("plugins/a.d.ts"));
}
