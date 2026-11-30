use std::sync::Mutex;

use serde_json::json;

use super::*;

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, Value)>>);

impl Host for Recorder {
    fn call(&self, function: &str, arguments: Value) -> Result<Value, String> {
        self.0.lock().expect("lock").push((function.to_owned(), arguments.clone()));
        match function {
            "text" => Ok(json!(format!("text of {}", arguments.as_str().unwrap_or_default()))),
            "llm" => Ok(json!(format!("answer to {}", arguments["prompt"].as_str().unwrap_or_default()))),
            "fail" => Err("it failed".into()),
            _ => Ok(Value::Null),
        }
    }
}

fn go(source: &str, export: &str, arguments: &[Value], data: Value) -> (Result<Value, String>, Arc<Recorder>) {
    let host = Arc::new(Recorder::default());
    let result = run("test.js", source, export, arguments, &data, host.clone(), Arc::new(AtomicBool::new(false)));
    (result, host)
}

#[test]
fn recursion_without_end_is_an_error_whatever_stack_the_caller_has_left() {
    let endless = "export default function f() { return f() + 1; }";
    let small = std::thread::Builder::new().stack_size(256 * 1024);
    let ran = small
        .spawn(move || {
            let (result, _) = go(endless, "default", &[], json!({}));
            let spec = exported("spec.js", "function f() { return f() + 1; }\nexport default f();", "default");
            let found = exports("spec.js", "function f() { return f() + 1; }\nf();\nexport const run = 1;", "run");
            let empty = empty_function("spec.js", "function f() { return f() + 1; }\nf();", "default");
            (result, spec, found, empty)
        })
        .expect("thread")
        .join()
        .expect("a runaway script never takes the caller's thread down");
    let refused = ran.0.expect_err("the stack runs out");
    assert!(refused.to_lowercase().contains("stack"), "{refused}");
    assert!(ran.1.is_err());
    assert!(!ran.2 && !ran.3);
}

#[test]
fn a_script_that_keeps_allocating_fails_instead_of_taking_the_machine_s_memory() {
    let hog = r#"
      export default function () {
        const kept = [];
        for (let i = 0; i < 256; i++) kept.push("x".repeat(1 << 20) + i);
        return kept.length;
      }"#;
    let (result, _) = go(hog, "default", &[], json!({}));
    let refused = result.expect_err("256 MiB is past what a script may hold");
    assert!(refused.to_lowercase().contains("memory"), "{refused}");
    let (after, _) = go("export default () => 1 + 1;", "default", &[], json!({}));
    assert_eq!(after, Ok(json!(2)), "the next script starts fresh");
}

#[test]
fn a_script_that_recurses_without_end_fails_instead_of_overflowing_the_stack() {
    let (result, _) =
        go("const deeper = () => deeper() + 1;\nexport default () => deeper();", "default", &[], json!({}));
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn a_prompt_is_a_function_of_its_context() {
    let source = r##"
      export default function (ctx) {
        const lines = [ctx.text("prompts/role.md"), "# Environment", `- Working directory: ${ctx.cwd}`];
        if (ctx.tools.includes("Bash")) lines.push("bash on");
        return lines.join("\n");
      }"##;
    let (result, host) = go(source, "default", &[], json!({ "cwd": "/repo", "tools": ["Read"] }));
    assert_eq!(result, Ok(json!("text of prompts/role.md\n# Environment\n- Working directory: /repo")));
    assert_eq!(host.0.lock().expect("lock")[0].0, "text");
}

#[test]
fn a_tool_gets_its_input_and_calls_back_through_its_context() {
    let source = r#"
      export const spec = { name: "Echo" };
      export function run(input, ctx) {
        ctx.log("working");
        return { said: ctx.llm(`say ${input.word}`), custom: ctx.anything({ x: 1 }) };
      }"#;
    let (result, host) = go(source, "run", &[json!({ "word": "hi" })], json!({}));
    assert_eq!(result, Ok(json!({ "said": "answer to say hi", "custom": null })));
    let calls: Vec<String> = host.0.lock().expect("lock").iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(calls, ["log", "llm", "anything"]);
}

#[test]
fn a_host_error_is_a_javascript_exception_and_a_script_error_is_reported() {
    let caught = r#"export function run(_, ctx) { try { ctx.call("fail") } catch (e) { return e.message } }"#;
    assert_eq!(go(caught, "run", &[json!(null)], json!({})).0, Ok(json!("it failed")));
    let broken = r#"export function run() { return missing.value }"#;
    let error = go(broken, "run", &[json!(null)], json!({})).0.expect_err("broken");
    assert!(error.contains("missing"), "{error}");
}

#[test]
fn an_async_function_is_awaited() {
    let source = r#"export async function run(input) { return input * 2 }"#;
    assert_eq!(go(source, "run", &[json!(21)], json!({})).0, Ok(json!(42)));
}

#[test]
fn stopping_interrupts_a_script_that_never_ends() {
    let host = Arc::new(Recorder::default());
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        flag.store(true, Ordering::Relaxed);
    });
    let started = std::time::Instant::now();
    let result = run("loop.js", "export function run() { for (;;) {} }", "run", &[], &json!({}), host, stop);
    assert_eq!(result, Err("cancelled".to_owned()));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn an_exported_value_is_read_without_running_anything_else() {
    let source = r#"export const spec = { name: "Echo", input: { type: "object" } }; export function run() {}"#;
    assert_eq!(exported("echo.js", source, "spec"), Ok(json!({ "name": "Echo", "input": { "type": "object" } })));
    assert!(exported("bad.js", "export const spec = ", "spec").is_err());
}

#[test]
fn an_outline_marks_the_functions_an_export_holds() {
    let source =
        r#"export const hooks = { Stop: () => 1, PreToolUse: [{ matcher: "Bash", run(input) { return input; } }] };"#;
    let shape = outline("agent.ts", source, "hooks").expect("outline");
    let function = json!({ "$function": true });
    assert_eq!(shape, json!({ "Stop": function, "PreToolUse": [{ "matcher": "Bash", "run": function }] }));
    assert_eq!(outline("agent.ts", "export const spec = {};", "hooks"), Ok(serde_json::Value::Null));
}

#[test]
fn an_export_that_is_not_a_function_is_its_own_value() {
    let source = r#"export const spec = { name: "Echo", description: "Says it back." };"#;
    assert_eq!(go(source, "spec.description", &[], json!({})).0, Ok(json!("Says it back.")));
}

#[test]
fn whether_a_module_exports_a_name_is_known_without_running_it() {
    let source = r#"export const spec = {}; export function execute(input) { return input }"#;
    assert!(exports("echo.js", source, "execute"));
    assert!(!exports("echo.js", source, "run"));
    assert!(!exports("bad.js", "export const spec = ", "spec"));
    let nested = r#"export default { tools: { look: { run() {}, sites() { return [] } }, poke: { run() {} } } };"#;
    assert!(exports("server.js", nested, "default.tools.look.sites"));
    assert!(!exports("server.js", nested, "default.tools.poke.sites"));
    assert!(!exports("server.js", nested, "default.tools.gone.sites"));
}

#[test]
fn a_function_with_an_empty_body_is_known_as_empty() {
    let empty = |source: &str| empty_function("hook.js", source, "default");
    assert!(empty("export default (input, ctx) => {};"));
    assert!(empty("export default function (input) {}"));
    assert!(empty("export default async function named(input, ctx) {\n}"));
    assert!(!empty("export default (input) => ({ decision: 'block' });"));
    assert!(!empty("export default (input) => { return input };"));
    assert!(!empty("export const event = 'Stop';"));
}

struct Slow;

impl Host for Slow {
    fn call(&self, _function: &str, _arguments: Value) -> Result<Value, String> {
        std::thread::sleep(std::time::Duration::from_millis(150));
        Ok(Value::Null)
    }
}

#[test]
fn a_script_that_never_ends_is_stopped_by_its_running_time_even_with_nobody_to_stop_it() {
    let stop = Arc::new(AtomicBool::new(false));
    let busy = Limit::Busy(std::time::Duration::from_millis(100));
    let source = "export function run() { for (;;) {} }";
    let started = std::time::Instant::now();
    let host = Arc::new(Recorder::default());
    let result = run_limited("loop.js", source, "run", &[], &json!({}), host, Arc::clone(&stop), busy);
    let error = result.expect_err("the budget ends it");
    assert!(error.contains("running time"), "{error}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(!stop.load(Ordering::Relaxed));
}

#[test]
fn waiting_on_the_host_does_not_count_as_running_time() {
    let stop = Arc::new(AtomicBool::new(false));
    let busy = Limit::Busy(std::time::Duration::from_millis(200));
    let source = r#"export function run(_, ctx) { ctx.log("a"); ctx.log("b"); ctx.log("c"); return "done" }"#;
    let result = run_limited("slow.js", source, "run", &[json!(null)], &json!({}), Arc::new(Slow), stop, busy);
    assert_eq!(result, Ok(json!("done")), "450 ms waiting on the host, little of it running");
}

#[test]
fn every_run_has_a_running_time_budget() {
    assert!(MOST_BUSY >= std::time::Duration::from_secs(10) && MOST_BUSY <= std::time::Duration::from_secs(300));
}

#[test]
fn a_script_past_its_time_limit_fails_without_stopping_its_caller() {
    let host = Arc::new(Recorder::default());
    let stop = Arc::new(AtomicBool::new(false));
    let limit = Some(std::time::Duration::from_millis(100));
    let source = "export function run() { for (;;) {} }";
    let result = run_within("loop.js", source, "run", &[], &json!({}), host, Arc::clone(&stop), limit);
    let error = result.expect_err("the limit ends it");
    assert!(error.contains("timed out"), "{error}");
    assert!(!stop.load(Ordering::Relaxed), "the caller's stop flag is the caller's to set");
}

#[test]
fn modules_import_each_other_by_the_names_they_were_given() {
    let modules = [
        ("lib/a.js".to_owned(), "export const twice = (n) => n * 2; export const shared = { count: 0 };".to_owned()),
        ("lib/b.js".to_owned(), "import { twice, shared } from \"lib/a.js\"; shared.count += 1; export const four = twice(2);".to_owned()),
        (
            "entry".to_owned(),
            "import { four } from \"lib/b.js\"; import { shared } from \"lib/a.js\"; export const out = (n) => ({ n: four + n, count: shared.count });".to_owned(),
        ),
    ];
    let host = Arc::new(Recorder::default());
    let stop = Arc::new(AtomicBool::new(false));
    let result = run_modules(&modules, "entry", "out", &[json!(1)], host, stop, Limit::Busy(MOST_BUSY));
    assert_eq!(result, Ok(json!({ "n": 5, "count": 1 })));
    let missing = [("entry".to_owned(), "import { x } from \"nowhere\"; export const out = x;".to_owned())];
    let host = Arc::new(Recorder::default());
    let stop = Arc::new(AtomicBool::new(false));
    assert!(run_modules(&missing, "entry", "out", &[], host, stop, Limit::Busy(MOST_BUSY)).is_err());
}

#[derive(Default)]
struct Timings(Mutex<Vec<String>>);

struct Named(Vec<String>);

impl tracing::field::Visit for Named {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}={value:?}", field.name()));
    }
}

impl tracing::Subscriber for Timings {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if event.metadata().target() == "timing" {
            let mut named = Named(Vec::new());
            event.record(&mut named);
            self.0.lock().expect("lock").push(named.0.join(" "));
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn every_run_tells_how_long_it_took_and_how_much_was_spent_waiting_on_the_app() {
    let timings = Arc::new(Timings::default());
    let dispatch = tracing::Dispatch::from(Arc::clone(&timings));
    tracing::dispatcher::with_default(&dispatch, || {
        let (result, _) = go("export default (ctx) => ctx.text('a')", "default", &[], json!({}));
        assert!(result.is_ok());
    });
    let told = timings.0.lock().expect("lock").clone();
    assert_eq!(told.len(), 1, "{told:?}");
    for expected in ["timing=\"script.run\"", "script.entry=\"test.js\"", "duration_us=", "waited_us=", "busy_us="] {
        assert!(told[0].contains(expected), "{expected} in {}", told[0]);
    }
    assert!(told[0].contains("outcome=\"success\""));
}

#[test]
fn modules_that_import_each_other_load_like_any_other() {
    let modules = [
        ("a.ts".to_owned(), "import { twice } from 'b.ts'; export const one = () => 1; export const answer = () => twice();".to_owned()),
        ("b.ts".to_owned(), "import { one } from 'a.ts'; export const twice = () => one() + one();".to_owned()),
    ];
    for (entry, export) in [("a.ts", "answer"), ("b.ts", "twice")] {
        let ran = run_modules(&modules, entry, export, &[], Arc::new(Recorder::default()), Arc::default(), Limit::Busy(MOST_BUSY));
        assert_eq!(ran, Ok(serde_json::json!(2)), "{entry}");
    }
    let lost = [("a.ts".to_owned(), "import 'gone.ts'; export const answer = 1;".to_owned())];
    assert!(exported_in(&lost, "a.ts", "answer").is_err_and(|why| why.contains("gone.ts")));
}
