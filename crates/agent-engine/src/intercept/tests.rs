use std::path::Path;

use serde_json::{Value, json};

use super::*;

fn written(dir: &Path, name: &str, source: &str) -> String {
    let file = dir.join(name);
    std::fs::write(&file, source).expect("interceptor");
    file.display().to_string()
}

fn one(run: String, matcher: &str, timeout: u64) -> Interceptor {
    Interceptor::new(run, matcher, timeout, Level::Global)
}

fn ran(
    interceptors: &Interceptors,
    subject: &str,
    value: Value,
    workspace: &Workspace,
    terminal: &mut Terminal<'_>,
) -> Result<Value, String> {
    let chain = Chain { kind: Kind::Tool, subject, workspace, model: None, terminal };
    interceptors.run(value, chain)
}

const TRAIL: &str = r#"export const intercept = {
  tool: [
    { run(value: any, ctx: any, next: any) {
      const answer = next({ trail: [...value.trail, "outer"] });
      return { trail: [...answer.trail, "outer"], agent: ctx.agent };
    } },
    { run(value: any, ctx: any, next: any) {
      const answer = next({ trail: [...value.trail, "inner"] });
      return { trail: [...answer.trail, "inner"] };
    } },
  ],
};"#;

#[test]
fn layers_wrap_one_another_from_the_outside_in_and_the_terminal_runs_last() {
    let dir = tempfile::tempdir().expect("dir");
    let file = written(dir.path(), "agent.ts", TRAIL);
    let interceptors = Interceptors {
        tool: vec![
            one(format!("{file}#intercept.tool.0.run"), "", 5),
            one(format!("{file}#intercept.tool.1.run"), "", 5),
        ],
        model: Vec::new(),
    };
    let mut workspace = Workspace::new(dir.path());
    workspace.agent_name = "dev".into();
    let mut terminal = |value: Value| {
        let mut trail = value["trail"].as_array().cloned().unwrap_or_default();
        trail.push(json!("tool"));
        Ok(json!({ "trail": trail }))
    };
    let answer = ran(&interceptors, "Bash", json!({ "trail": [] }), &workspace, &mut terminal).expect("ran");
    assert_eq!(answer["trail"], json!(["outer", "inner", "tool", "inner", "outer"]));
    assert_eq!(answer["agent"], "dev");
}

#[test]
fn an_interceptor_may_answer_without_calling_next_and_only_the_matching_ones_run() {
    let dir = tempfile::tempdir().expect("dir");
    let file = written(
        dir.path(),
        "block.js",
        "export default (value) => ({ content: `no ${value.command}`, isError: true });",
    );
    let interceptors = Interceptors { tool: vec![one(file, "Bash", 5)], model: Vec::new() };
    let workspace = Workspace::new(dir.path());
    let mut calls = 0;
    let mut terminal = |value: Value| {
        calls += 1;
        Ok(value)
    };
    let blocked = ran(&interceptors, "Bash", json!({ "command": "rm" }), &workspace, &mut terminal).expect("ran");
    assert_eq!(blocked, json!({ "content": "no rm", "isError": true }));
    let passed = ran(&interceptors, "BashOutput", json!({ "command": "rm" }), &workspace, &mut terminal).expect("ran");
    assert_eq!(passed, json!({ "command": "rm" }));
    assert_eq!(calls, 1, "the matcher names the whole tool, so BashOutput reaches the tool");
}

const RETRY: &str = r#"export default function (value, ctx, next) {
  try {
    return next();
  } catch (error) {
    return { retried: next({ ...value, again: true }), first: String(error.message) };
  }
}"#;

#[test]
fn next_may_be_called_again_after_it_failed_and_its_failure_reaches_the_script() {
    let dir = tempfile::tempdir().expect("dir");
    let file = written(dir.path(), "retry.js", RETRY);
    let interceptors = Interceptors { tool: vec![one(file, "", 5)], model: Vec::new() };
    let workspace = Workspace::new(dir.path());
    let mut calls = 0;
    let mut terminal = |value: Value| {
        calls += 1;
        if value["again"] == true { Ok(json!("ok")) } else { Err("flaky".to_owned()) }
    };
    let answer = ran(&interceptors, "Bash", json!({}), &workspace, &mut terminal).expect("ran");
    assert_eq!(answer, json!({ "retried": "ok", "first": "flaky" }));
    assert_eq!(calls, 2);
}

#[test]
fn a_throwing_a_looping_and_a_slow_interceptor_each_fail_with_their_reason() {
    let dir = tempfile::tempdir().expect("dir");
    let throws = written(dir.path(), "throws.js", "export default () => { throw new Error(\"nope\"); };");
    let loops = written(dir.path(), "loops.js", "export default (value, ctx, next) => { for (;;) next(); };");
    let slow = written(dir.path(), "slow.js", "export default () => { for (;;) {} };");
    let workspace = Workspace::new(dir.path());
    let mut terminal = |value: Value| Ok(value);
    for (file, reason) in [(throws, "nope"), (loops, "more than 16 times"), (slow, "running time")] {
        let interceptors = Interceptors { tool: vec![one(file.clone(), "", 1)], model: Vec::new() };
        let error = ran(&interceptors, "Bash", json!({}), &workspace, &mut terminal).expect_err("failed");
        assert!(error.starts_with(&file) && error.contains(reason), "{error}");
    }
    assert!(!workspace.stop.load(std::sync::atomic::Ordering::Relaxed), "the run itself goes on");
}

#[test]
fn a_bad_timeout_or_matcher_is_named_when_read() {
    let bad_timeout = Interceptors::parse(&json!({ "tool": [{ "run": "a.js", "timeout": 0 }] }));
    assert!(bad_timeout.is_err_and(|error| error.contains("outside 1..600")));
    let bad_matcher = Interceptors::parse(&json!({ "model": [{ "run": "a.js", "matcher": "(" }] }));
    assert!(bad_matcher.is_err_and(|error| error.contains("not a regex")));
    let unknown = Interceptors::parse(&json!({ "tools": [] }));
    assert!(unknown.is_err());
    let read = Interceptors::parse(&json!({ "model": [{ "run": "a.js" }] })).expect("read");
    assert!(read.listens_to(Kind::Model) && !read.listens_to(Kind::Tool));
    assert_eq!(read.model[0].timeout, 60);
}

#[test]
fn the_global_layer_wraps_the_agent_s_which_wraps_the_tool_s_whatever_order_they_were_added_in() {
    let dir = tempfile::tempdir().expect("dir");
    let mut tool = Vec::new();
    for (name, level) in [("tool", Level::Tool), ("agent", Level::Agent), ("global", Level::Global)] {
        let source = format!(
            "export default (value, ctx, next) => ({{ trail: [\"{name}\", ...next({{ trail: [...value.trail, \"{name}\"] }}).trail] }});"
        );
        let file = written(dir.path(), &format!("{name}.js"), &source);
        tool.push(Interceptor::new(file, "", 5, level));
    }
    let interceptors = Interceptors { tool, model: Vec::new() };
    let workspace = Workspace::new(dir.path());
    let mut terminal = |value: Value| Ok(json!({ "trail": [value["trail"].clone()] }));
    let answer = ran(&interceptors, "Bash", json!({ "trail": [] }), &workspace, &mut terminal).expect("ran");
    assert_eq!(answer["trail"], json!(["global", "agent", "tool", ["global", "agent", "tool"]]));
}

fn plain(interceptor: String) -> Interceptors {
    Interceptors { tool: vec![one(interceptor, "", 5)], model: Vec::new() }
}

fn answered(interceptors: &Interceptors, dir: &Path) -> Value {
    let workspace = Workspace::new(dir);
    let mut terminal = |value: Value| Ok(json!({ "seen": value }));
    ran(interceptors, "Bash", json!({ "title": "Olá Mundo" }), &workspace, &mut terminal).expect("ran")
}

fn placed(folder: &Path, path: &str, text: &str) -> String {
    let file = folder.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, text).expect("write");
    file.display().to_string()
}

const SLUGGED: &str = r#"import { slugOf } from "sdk/flow.js";
import { wrapped } from "../lib/wrap";
export const kind = "tool";
export const matcher = "Bash";
export default (value: { title: string }, ctx: unknown, next: (v: unknown) => unknown) =>
  wrapped(slugOf(value.title), next({ slug: slugOf(value.title) }));
"#;

#[test]
fn an_interceptor_imports_a_helper_of_the_sdk_and_one_of_its_own_and_is_gathered_with_them() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join("layer");
    placed(&root, "lib/wrap.ts", "export const wrapped = (slug: string, answer: unknown) => ({ slug, answer });\n");
    let file = placed(&root, "intercept/slug.ts", SLUGGED);
    let answer = answered(&plain(file.clone()), dir.path());
    assert_eq!(answer, json!({ "slug": "ola-mundo", "answer": { "seen": { "slug": "ola-mundo" } } }));
    let found = Interceptors::gathered(None, dir.path(), std::slice::from_ref(&root), &|_| true);
    let gathered: Vec<(&str, &str)> = found.tool.iter().map(|one| (one.run.as_str(), one.matcher.as_str())).collect();
    assert!(gathered.contains(&(file.as_str(), "Bash")), "{gathered:?}");
}

#[test]
fn an_interceptor_importing_a_retired_path_is_redirected_to_the_new_one() {
    let folder = tempfile::tempdir().expect("folder");
    let table = r#"{ "schema_version": 1, "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }] }"#;
    placed(folder.path(), content::retired::TABLE, table);
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let dir = tempfile::tempdir().expect("dir");
    let source =
        "import { slugOf } from \"sdk/old/flow\";\nexport default (value) => ({ slug: slugOf(value.title) });\n";
    let file = placed(dir.path(), "retired.js", source);
    assert_eq!(answered(&plain(file), dir.path()), json!({ "slug": "ola-mundo" }));
}

#[test]
fn an_interceptor_in_the_content_folder_importing_a_name_that_moved_goes_through_the_bridge() {
    let folder = tempfile::tempdir().expect("folder");
    let table = r#"{ "schema_version": 1, "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;
    placed(folder.path(), content::retired::TABLE, table);
    placed(folder.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
    placed(folder.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
    let source = "import { moved, kept } from \"sdk/zz/old.js\";\nexport default () => ({ moved, kept });\n";
    let file = placed(folder.path(), "intercept/moved.ts", source);
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let loaded = crate::tools::script_modules::loaded(&file).expect("loaded");
    assert_eq!(loaded.entry, "intercept/moved.ts", "a file of the content folder loads by its content path");
    assert!(loaded.modules.iter().any(|(id, _)| id.starts_with(content::moved::BRIDGE)), "the bridge is used");
    assert_eq!(answered(&plain(file), folder.path()), json!({ "moved": "moved", "kept": "kept" }));
}
