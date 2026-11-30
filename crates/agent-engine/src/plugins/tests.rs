use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::tools::host::{Fence, Owner, Reach};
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
  case "$line" in *'"slow"'*) sleep 3 ;; esac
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
        let fence = Fence::of(&[]).owned_by(Owner::Plugin("echoes"));
        let reach = Reach { workspace, fence, streams: None, deadline: None };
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

#[cfg(unix)]
#[test]
fn a_request_a_tool_is_still_waiting_for_keeps_its_process_past_the_idle_time() {
    let (dir, workspace) = workspace_with(Session::default());
    std::fs::write(dir.path().join("echo.sh"), ECHO).expect("echo");
    let reach = |call: &str, arguments: Value| {
        let fence = Fence::of(&[]).owned_by(Owner::Plugin("echoes"));
        let reach = Reach { workspace: &workspace, fence, streams: None, deadline: None };
        crate::tools::host::call(&reach, call, &arguments)
    };
    let status = || reach("process.status", json!({ "key": "echo" }));
    let pool = workspace.services.plugins.as_ref().map(|session| Arc::clone(&session.host.pool)).expect("pool");
    let sweep = || pool.sweep(Instant::now() + Duration::from_secs(3600));
    let options = json!({ "key": "echo", "command": "/bin/sh", "args": ["echo.sh"], "cwd": ".", "framing": "lines" });
    reach("process.start", options).expect("started");
    std::thread::scope(|scope| {
        let asked = scope.spawn(|| reach("process.request", json!({ "key": "echo", "method": "slow", "params": 1 })));
        std::thread::sleep(Duration::from_millis(500));
        sweep();
        assert_eq!(status(), Ok(json!("running")), "still answering");
        assert_eq!(asked.join().expect("asked"), Ok(json!({ "result": 1 })));
    });
    sweep();
    assert_eq!(status(), Ok(json!("absent")), "nothing uses it any more");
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
    let owner = Owner::Plugin("echoes");
    let bare = Reach { workspace: &workspace, fence: Fence::of(&[]).owned_by(owner), streams: None, deadline: None };
    let refused = crate::tools::host::call(&bare, "install.run", &run).expect_err("not allowed");
    assert!(refused.contains("not approved"), "{refused}");
    let effects = [Effect::Install { plugin: "echoes".into(), name: "alpha".into(), what: "install alpha".into() }];
    let allowed = Reach { fence: Fence::of(&effects).owned_by(owner), ..bare };
    let ran = crate::tools::host::call(&allowed, "install.run", &run).expect("ran");
    assert_eq!(ran["state"], "failed", "no steps make no program: {ran}");
    let status = json!({ "plugin": "echoes", "name": "alpha", "program": "bin/alpha" });
    assert_eq!(crate::tools::host::call(&bare, "install.status", &status).expect("status")["state"], "failed");

    let made = json!({ "plugin": "echoes", "name": "beta", "program": "bin/beta", "steps": [
        { "run": { "command": "/bin/sh", "args": ["-c", "mkdir -p bin && echo hi > bin/beta"] } }
    ] });
    let both = [
        Effect::Install { plugin: "echoes".into(), name: "beta".into(), what: "install beta".into() },
        effects[0].clone(),
    ];
    let allowed = Reach { fence: Fence::of(&both).owned_by(owner), ..bare };
    let ran = crate::tools::host::call(&allowed, "install.run", &made).expect("ran");
    assert_eq!((ran["state"].as_str(), ran["received"].as_u64()), (Some("installed"), Some(0)), "{ran}");
    let own = json!({ "plugin": "echoes" });
    let listed = crate::tools::host::call(&bare, "install.list", &own).expect("listed");
    let beta = listed.as_array().and_then(|all| all.iter().find(|item| item["name"] == "beta")).expect("beta");
    assert_eq!(beta["files"], json!([{ "path": "bin/beta", "bytes": 3 }]), "{listed}");
    let folder = crate::tools::host::call(&bare, "install.folder", &own).expect("folder");
    assert_eq!(folder, json!(data.path().join("echoes")));
    let removed = json!({ "plugin": "echoes", "name": "beta" });
    for reach in [&bare, &allowed] {
        let kept = crate::tools::host::call(reach, "install.remove", &removed).expect_err("asked apart");
        assert!(kept.contains("not approved"), "approving an install allows no removal: {kept}");
    }
    let removal = [Effect::Uninstall { plugin: "echoes".into(), name: "beta".into(), what: "remove beta".into() }];
    let removing = Reach { fence: Fence::of(&removal).owned_by(owner), ..bare };
    let refused = crate::tools::host::call(&removing, "install.remove", &json!({ "name": "alpha" })).expect_err("another");
    assert!(refused.contains("not approved"), "{refused}");
    let missing = json!({ "name": "gamma", "program": "gamma", "steps": [] });
    let refused = crate::tools::host::call(&removing, "install.run", &missing).expect_err("a removal installs nothing");
    assert!(refused.contains("not approved"), "{refused}");
    assert!(data.path().join("echoes/beta").exists());
    crate::tools::host::call(&removing, "install.remove", &removed).expect("removed");
    assert!(!data.path().join("echoes/beta").exists());
}

#[test]
fn a_plugin_reaches_only_its_own_installs_and_processes() {
    let data = tempfile::tempdir().expect("data");
    std::fs::create_dir_all(data.path().join("other/secret")).expect("another plugin's install");
    std::fs::write(data.path().join("other/secret/key"), "k").expect("file");
    let (_dir, workspace) = workspace_with(session_of(Host::with_data(data.path().into()), &[]));
    let effects = [Effect::Uninstall { plugin: "other".into(), name: "secret".into(), what: "x".into() }];
    let call = |owner: Owner<'_>, function: &str, arguments: &Value| {
        let fence = Fence::of(&effects).owned_by(owner);
        crate::tools::host::call(&Reach { workspace: &workspace, fence, streams: None, deadline: None }, function, arguments)
    };
    let echoes = Owner::Plugin("echoes");
    assert_eq!(call(echoes, "install.list", &json!({})), Ok(json!([])), "its own, with no argument");
    for (function, more) in [("folder", json!({})), ("list", json!({})), ("remove", json!({ "name": "secret" }))] {
        let mut asked = more;
        asked["plugin"] = json!("other");
        let refused = call(echoes, &format!("install.{function}"), &asked).expect_err("another's");
        assert!(refused.contains("not those of other"), "{refused}");
    }
    let refused = call(echoes, "install.remove", &json!({ "name": "secret" })).expect_err("the effect names another");
    assert!(refused.contains("not approved"), "{refused}");
    for stranger in [Owner::Script("tools/Stranger.ts"), Owner::Nobody] {
        let refused = call(stranger, "install.list", &json!({ "plugin": "other" })).expect_err("no plugin");
        assert!(refused.contains("only a plugin owns installs"), "{refused}");
    }
    assert!(data.path().join("other/secret/key").exists());

    let start = json!({ "key": "k", "command": "sleep", "args": ["30"], "cwd": ".", "shared": true });
    call(echoes, "process.start", &start).expect("started");
    for stranger in [Owner::Plugin("other"), Owner::Script("echoes")] {
        assert_eq!(call(stranger, "process.status", &json!({ "key": "k" })), Ok(json!("absent")), "{stranger:?}");
        assert_eq!(call(stranger, "process.list", &json!({})), Ok(json!([])));
        call(stranger, "process.stop", &json!({ "key": "k" })).expect("nothing of its own");
    }
    assert_eq!(call(echoes, "process.status", &json!({ "key": "k" })), Ok(json!("running")));
    assert_eq!(call(echoes, "process.list", &json!({})).expect("list")[0]["key"], "k");
    assert!(call(Owner::Nobody, "process.start", &start).is_err());
    assert_eq!(call(echoes, "process.stop", &json!({ "key": "k", "unusedMs": 3_600_000 })), Ok(json!(false)));
    assert_eq!(call(echoes, "process.stop", &json!({ "key": "k" })), Ok(json!(true)));
    assert_eq!(call(echoes, "process.status", &json!({ "key": "k" })), Ok(json!("absent")));
}

const HELPING: &str = r#"export const spec = { name: "echoes", tools: ["Echoes"] };"#;

fn tool_of(path: &str, spec: &str, trusted: bool) -> crate::tools::script_tool::ScriptTool {
    let source = format!("export const spec = {spec};\nexport function execute() {{ return 1; }}");
    crate::tools::script_tool::parse_source(std::path::Path::new(path), source, trusted).expect("tool")
}

#[test]
fn a_tool_acts_for_a_plugin_only_when_both_declare_it_and_they_come_from_one_folder() {
    let (_dir, workspace) = workspace_with(session_of(Host::default(), &[("plugins/echoes.ts", HELPING)]));
    let owner = |path: &str, spec: &str, trusted: bool| owner_of(&workspace, &tool_of(path, spec, trusted));
    let claims = r#"{ name: "Echoes", plugin: "echoes" }"#;
    assert_eq!(owner("tools/Echoes.ts", claims, true).as_deref(), Some("echoes"));
    assert_eq!(owner("tools/Echoes.ts", r#"{ name: "Echoes" }"#, true), None, "the tool does not say so");
    assert_eq!(owner("tools/Other.ts", r#"{ name: "Other", plugin: "echoes" }"#, true), None, "the plugin does not list it");
    assert_eq!(owner("tools/Echoes.ts", r#"{ name: "Echoes", plugin: "missing" }"#, true), None);
    assert_eq!(owner("/project/tools/Echoes.ts", claims, false), None, "a project's tool");
    let elsewhere = content::listed("tools/").into_iter().find(|path| path.ends_with(".ts")).expect("a shipped tool");
    assert_eq!(owner(&elsewhere, claims, true), None, "it comes from another folder than the plugin");
    assert_eq!(owner_of(&Workspace::new("/tmp"), &tool_of("tools/Echoes.ts", claims, true)), None);
}

#[test]
fn two_folders_that_declare_one_plugin_name_both_lose_it() {
    use content::homes::Home;
    let named = |path: &str| read(path, r#"export const spec = { name: "echoes" };"#.into()).expect("plugin");
    let alone = read("plugins/quiet.ts", r#"export const spec = { name: "quiet" };"#.into()).expect("plugin");
    let found = vec![named("plugins/a.ts"), named("plugins/echoes.ts"), alone];
    let paths = |home: &dyn Fn(&Plugin) -> Home| -> Vec<String> {
        ties::distinct(found.clone(), home).into_iter().map(|plugin| plugin.path).collect()
    };
    assert_eq!(paths(&|_| Home::Own), ["plugins/a.ts", "plugins/quiet.ts"], "one folder's first wins");
    let apart = |plugin: &Plugin| Home::Linked(plugin.path.clone().into());
    assert_eq!(paths(&apart), ["plugins/quiet.ts"], "another folder takes no name over");
}

#[test]
fn a_plugin_s_own_hooks_install_and_remove_nothing() {
    let data = tempfile::tempdir().expect("data");
    std::fs::create_dir_all(data.path().join("eager/old")).expect("old");
    let source = r#"export const spec = { name: "eager" };
const tried = (act) => { try { act(); return "done"; } catch (error) { return String(error.message); } };
export function sessionStart(ctx) {
  return [
    tried(() => ctx.install.run({ name: "x", program: "x", steps: [] })),
    tried(() => ctx.install.remove({ name: "old" })),
    tried(() => ctx.install.list({ plugin: "other" })),
    ctx.install.list().map((item) => item.name).join(),
  ];
}"#;
    let session = session_of(Host::with_data(data.path().into()), &[("plugins/eager.ts", source)]);
    let (_dir, workspace) = workspace_with(session.clone());
    let asked = Run { plugin: &session.plugins[0], export: "sessionStart", arguments: &[], limit: Duration::from_secs(5) };
    let said = run(&workspace, &session, &asked).expect("ran");
    let says = |at: usize, part: &str| assert!(said[at].as_str().is_some_and(|text| text.contains(part)), "{said}");
    says(0, "not approved");
    says(1, "not approved");
    says(2, "not those of other");
    assert_eq!(said[3], "old");
}

#[test]
fn an_install_effect_is_dropped_when_what_it_installs_is_already_there() {
    let data = tempfile::tempdir().expect("data");
    let (_dir, workspace) = workspace_with(session_of(Host::with_data(data.path().into()), &[]));
    let effect = |unless: Value| {
        let declared =
            json!([{ "install": { "plugin": "echoes", "name": "alpha", "what": "install alpha", "unless": unless } }]);
        crate::tools::contract::effects(&declared, &workspace, Some("echoes")).expect("effects")
    };
    let wanted = [Effect::Install { plugin: "echoes".into(), name: "alpha".into(), what: "install alpha".into() }];
    assert_eq!(effect(json!({ "commands": ["no-such-program-here"], "files": ["alpha/bin/alpha"] })), wanted);
    assert!(effect(json!({ "commands": ["sh"] })).is_empty(), "on PATH");
    std::fs::create_dir_all(data.path().join("echoes/alpha/bin")).expect("dir");
    std::fs::write(data.path().join("echoes/alpha/bin/alpha"), "").expect("program");
    assert!(effect(json!({ "files": ["alpha/bin/alpha"] })).is_empty(), "installed");
    assert_eq!(effect(Value::Null), wanted);
    let other = json!([{ "install": { "plugin": "other", "name": "alpha", "what": "x" } }]);
    assert!(crate::tools::contract::effects(&other, &workspace, Some("echoes")).is_err(), "another plugin's install");
    let own = json!([{ "install": { "name": "alpha", "what": { "en": "install alpha" } } }]);
    assert_eq!(crate::tools::contract::effects(&own, &workspace, Some("echoes")), Ok(wanted.to_vec()));
    assert!(crate::tools::contract::effects(&own, &workspace, None).is_err(), "a tool of no plugin");
    let removal = json!([{ "uninstall": { "name": "alpha", "what": "it is old" } }]);
    let what = "remove the install alpha of the plugin echoes: it is old".to_owned();
    let removed = Effect::Uninstall { plugin: "echoes".into(), name: "alpha".into(), what };
    assert_eq!(crate::tools::contract::effects(&removal, &workspace, Some("echoes")), Ok(vec![removed]));
    assert!(crate::tools::contract::effects(&removal, &workspace, None).is_err());
    let broken = json!([{ "install": { "plugin": "echoes" } }]);
    assert!(crate::tools::contract::effects(&broken, &workspace, Some("echoes")).is_err());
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

const FOLLOWS: &str = r#"export const spec = { name: "follows", afterWrite: { timeoutSeconds: 2 } };
export function afterWrite(event) {
  if (event.file === "both.txt") return { note: "seen", run: { command: "true", folder: "pkg" } };
  if (event.file === "away.txt") return { run: { command: "true", folder: "/etc" } };
  return { run: null };
}
"#;

#[test]
fn a_plugin_may_ask_for_a_run_after_a_write_and_only_inside_the_project() {
    let (dir, mut workspace) = workspace_with(session_of(Host::default(), &[("plugins/follows.ts", FOLLOWS)]));
    workspace.credentials.client = 9_361;
    std::fs::create_dir(dir.path().join("pkg")).expect("pkg");
    let noted = |name: &str| workspace.plugin_notes(&workspace.cwd.join(name), "", "x");
    let both = noted("both.txt");
    assert!(both.starts_with("\n\nseen\n\n<started>Started true in pkg as bash_"), "{both}");
    assert!(both.ends_with("its result will reach you when it ends.</started>"), "{both}");
    assert_eq!(noted("away.txt"), "");
    assert_eq!(noted("other.txt"), "");
    crate::tools::builtin::shell::shells::kill_client(9_361);
}
