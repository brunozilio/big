use std::collections::BTreeSet;
use std::sync::Arc;

use processes::{INSTALL_CALLS, Launch, Step, TAKEN};
use serde_json::{Value, json};

use super::{Host, session_of};
use crate::tools::host::{Fence, Owner, Reach, call, process};
use crate::tools::{Effect, Workspace};

const FILE: &str = "sdk/machine.ts";

fn typed(name: &str) -> BTreeSet<String> {
    let text = content::builtin_text(FILE).expect("the types are built in");
    let surface = script::exported(FILE, &text, "surface").expect("surface");
    let fields = surface[name].as_object().unwrap_or_else(|| panic!("{FILE} says nothing of {name}"));
    fields.keys().cloned().collect()
}

fn set<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    names.into_iter().map(str::to_owned).collect()
}

fn expected(error: &str) -> BTreeSet<String> {
    let (_, listed) = error.split_once(", expected ").unwrap_or_else(|| panic!("{error}"));
    let listed = listed.split(" at line").next().unwrap_or_default();
    listed.split('`').skip(1).step_by(2).map(str::to_owned).collect()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().expect("an object").keys().cloned().collect()
}

fn launch_with(more: &Value) -> BTreeSet<String> {
    let mut options = json!({ "command": "x", "cwd": "/w" });
    for (key, value) in more.as_object().expect("options") {
        options[key] = value.clone();
    }
    expected(&Launch::read(&options).expect_err("refused"))
}

fn step(value: Value) -> BTreeSet<String> {
    expected(&serde_json::from_value::<Step>(value).expect_err("refused").to_string())
}

#[test]
fn the_types_name_the_calls_and_the_start_options_the_host_reads() {
    assert_eq!(typed("install"), set(INSTALL_CALLS));
    assert_eq!(typed("agentProcess"), set(process::CALLS));
    let mut start = launch_with(&json!({ "nothing": 1 }));
    start.extend(set(TAKEN));
    assert_eq!(typed("start"), start);
    let nested = [
        ("message", json!({ "opening": [{ "nothing": 1 }] })),
        ("answer", json!({ "answers": { "a": { "nothing": 1 } } })),
        ("keep", json!({ "keep": [{ "nothing": 1 }] })),
        ("ready", json!({ "ready": { "nothing": 1 } })),
        ("framing", json!({ "framing": "nothing" })),
        ("protocol", json!({ "protocol": "nothing" })),
    ];
    for (name, options) in nested {
        assert_eq!(typed(name), launch_with(&options), "{name}");
    }
}

#[test]
fn the_types_name_the_steps_an_install_reads() {
    assert_eq!(typed("step"), step(json!({ "nothing": {} })));
    assert_eq!(typed("download"), step(json!({ "download": { "nothing": 1 } })));
    assert_eq!(typed("run"), step(json!({ "run": { "nothing": 1 } })));
    let archive = json!({ "download": { "url": "u", "sha256": "s", "archive": "nothing" } });
    assert_eq!(typed("archive"), step(archive));
}

#[test]
fn the_types_name_what_the_calls_answer() {
    let data = tempfile::tempdir().expect("data");
    let mut workspace = Workspace::new(data.path());
    workspace.services.plugins = Some(Arc::new(session_of(Host::with_data(data.path().into()), &[])));
    let effects = ["good", "bad"].map(|name| Effect::Install { plugin: "p".into(), name: name.into(), what: "x".into() });
    let fence = Fence::of(&effects).owned_by(Owner::Plugin("p"));
    let reach = Reach { workspace: &workspace, fence, streams: None, deadline: None };
    let asked = |function: &str, arguments: Value| call(&reach, function, &arguments).expect(function);
    let made = json!([{ "run": { "command": "/bin/sh", "args": ["-c", "echo > good"] } }]);
    let good = asked("install.run", json!({ "name": "good", "program": "good", "steps": made }));
    let bad = asked("install.run", json!({ "name": "bad", "program": "bad", "steps": [] }));
    let absent = asked("install.status", json!({ "name": "none", "program": "none" }));
    let mut status = keys(&good);
    status.extend(keys(&bad));
    assert_eq!(typed("installStatus"), status);
    let states = [&good, &bad, &absent].map(|one| one["state"].as_str().unwrap_or_default());
    assert!(set(states).is_subset(&typed("installState")), "{states:?}");
    let listed: BTreeSet<String> = asked("install.list", json!({})).as_array().expect("list").iter().flat_map(keys).collect();
    assert_eq!(typed("installListed"), listed);

    let started = asked("process.start", json!({ "key": "k", "command": "sleep", "args": ["30"], "cwd": ".", "port": true }));
    assert_eq!(typed("agentStarted"), keys(&started));
    let of_provider: BTreeSet<String> = typed("agentStarted").into_iter().filter(|name| name != "opened").collect();
    assert_eq!(typed("started"), of_provider);
    assert_eq!(typed("processListed"), keys(&asked("process.list", json!({}))[0]));
    use processes::Status::{Absent, Failed, Running, Starting};
    assert_eq!(typed("processState"), set([Running, Starting, Failed, Absent].map(processes::Status::name)));
}

#[test]
fn every_call_the_types_name_is_answered_and_no_other_is() {
    let mut workspace = Workspace::new(std::env::temp_dir());
    workspace.services.plugins = Some(Arc::new(session_of(Host::default(), &[])));
    let fence = Fence::of(&[]).owned_by(Owner::Plugin("p"));
    let reach = Reach { workspace: &workspace, fence, streams: None, deadline: None };
    let missing = |function: &str| call(&reach, function, &json!({})).is_err_and(|why| why.contains("is not a function"));
    for name in typed("agentProcess") {
        assert!(!missing(&format!("process.{name}")), "{name}");
    }
    assert!(missing("process.teleport"));
}

#[test]
fn the_effects_the_types_name_are_the_ones_a_tool_may_declare() {
    let workspace = Workspace::new("/tmp");
    let read = |value: Value| crate::tools::contract::effects(&json!([value]), &workspace, Some("p")).expect("effects");
    let what = json!({ "en": "in english", "es": "x", "pt-BR": "y" });
    assert_eq!(read(json!({ "install": { "name": "a", "what": what, "unless": { "commands": [], "files": [] } } })).len(), 1);
    assert_eq!(read(json!({ "uninstall": { "name": "a", "what": what } })).len(), 1);
    assert_eq!(read(json!({ "uninstall": { "name": "a" } })).len(), 1);
    assert_eq!(typed("installEffect"), set(["name", "what", "unless"]));
    assert_eq!(typed("uninstallEffect"), set(["name", "what"]));
}
