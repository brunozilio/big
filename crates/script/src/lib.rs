use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub mod bank;
pub mod cell;
mod clock;
pub mod session;
pub mod typescript;
pub mod worker;

use clock::Clock;
use rquickjs::{Context, Ctx, Function, Module, Runtime, Value as JsValue};
use serde_json::Value;

pub trait Host: Send + Sync {
    fn call(&self, function: &str, arguments: Value) -> Result<Value, String>;
}

const MOST_MEMORY: usize = 64 << 20;
pub(crate) const MOST_STACK: usize = 1 << 20;
pub(crate) const BEYOND_THE_LIMIT: usize = 4 << 20;

fn on_its_own_stack<T>(work: impl FnOnce() -> T) -> T {
    stacker::grow(MOST_STACK + BEYOND_THE_LIMIT, work)
}

pub(crate) fn runtime() -> rquickjs::Result<Runtime> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(MOST_MEMORY);
    runtime.set_max_stack_size(MOST_STACK);
    Ok(runtime)
}

pub(crate) const PRELUDE: &str = r#"
const call = (name, value) => {
  const answer = JSON.parse(globalThis.__host(name, JSON.stringify(value === undefined ? null : value)));
  if (answer.error !== undefined) throw new Error(answer.error);
  return answer.ok;
};
const space = (name) => new Proxy((...args) => call(name, args.length > 1 ? args : args[0]), {
  get: (run, key) => (typeof key === "string" ? space(`${name}.${key}`) : run[key]),
});
globalThis.__ctx = (data) => new Proxy({
  ...data,
  call,
  text: (path) => call("text", path),
  include: (path, extra) => call("include", { path, data: { ...data, ...(extra || {}) } }),
  llm: (request) => call("llm", typeof request === "string" ? { prompt: request } : request),
  tool: (name, input) => call("tool", { name, input: input || {} }),
  log: (text) => call("log", String(text)),
  readFile: (path) => call("readFile", path),
  writeFile: (path, text) => call("writeFile", { path, text }),
  exec: (command, options) => call("exec", { command, ...(options || {}) }),
  fetch: (url, options) => call("fetch", { url, ...(options || {}) }),
}, { get: (target, key) => (key in target ? target[key] : space(String(key))) });
"#;

pub const MOST_BUSY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Wall(Duration),
    Busy(Duration),
}

impl Limit {
    fn ended(self) -> String {
        match self {
            Self::Wall(limit) => format!("the script timed out after {limit:?}"),
            Self::Busy(limit) => format!(
                "the script used up its {limit:?} of running time (time waiting on the app does not count); it was stopped"
            ),
        }
    }
}

struct Timed {
    host: Arc<dyn Host>,
    clock: Clock,
    waited: Arc<AtomicU64>,
    ran_for_the_app: Arc<AtomicU64>,
}

fn nanos(spent: Duration) -> u64 {
    u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX)
}

impl Host for Timed {
    fn call(&self, function: &str, arguments: Value) -> Result<Value, String> {
        let (started, running) = (Instant::now(), self.clock.running());
        let answer = self.host.call(function, arguments);
        self.waited.fetch_add(nanos(started.elapsed()), Ordering::Relaxed);
        self.ran_for_the_app.fetch_add(nanos(self.clock.running().saturating_sub(running)), Ordering::Relaxed);
        answer
    }
}

pub fn run(
    name: &str,
    source: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
) -> Result<Value, String> {
    run_limited(name, source, export, arguments, data, host, stop, Limit::Busy(MOST_BUSY))
}

#[allow(clippy::too_many_arguments)]
pub fn run_within(
    name: &str,
    source: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
    limit: Option<Duration>,
) -> Result<Value, String> {
    let limit = limit.map_or(Limit::Busy(MOST_BUSY), Limit::Wall);
    run_limited(name, source, export, arguments, data, host, stop, limit)
}

#[allow(clippy::too_many_arguments)]
pub fn run_limited(
    name: &str,
    source: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
    limit: Limit,
) -> Result<Value, String> {
    let modules = [(name.to_owned(), typescript::plain(name, source)?)];
    on_its_own_stack(|| run_here(&modules, name, export, arguments, data, host, stop, limit))
}

#[allow(clippy::too_many_arguments)]
pub fn run_modules(
    modules: &[(String, String)],
    entry: &str,
    export: &str,
    arguments: &[Value],
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
    limit: Limit,
) -> Result<Value, String> {
    on_its_own_stack(|| run_here(modules, entry, export, arguments, &Value::Null, host, stop, limit))
}

#[allow(clippy::too_many_arguments)]
pub fn run_modules_in(
    modules: &[(String, String)],
    entry: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
    limit: Limit,
) -> Result<Value, String> {
    on_its_own_stack(|| run_here(modules, entry, export, arguments, data, host, stop, limit))
}

#[allow(clippy::too_many_arguments)]
fn run_here(
    modules: &[(String, String)],
    entry: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
    stop: Arc<AtomicBool>,
    limit: Limit,
) -> Result<Value, String> {
    let runtime = runtime().map_err(|error| error.to_string())?;
    let flag = Arc::clone(&stop);
    let timed_out = Arc::new(AtomicBool::new(false));
    let late = Arc::clone(&timed_out);
    let waited = Arc::new(AtomicU64::new(0));
    let for_the_app = Arc::new(AtomicU64::new(0));
    let clock = Clock::start();
    let host: Arc<dyn Host> =
        Arc::new(Timed { host, clock, waited: Arc::clone(&waited), ran_for_the_app: Arc::clone(&for_the_app) });
    let (started, running) = (Instant::now(), clock.running());
    let busy = move || {
        let app = Duration::from_nanos(for_the_app.load(Ordering::Relaxed));
        clock.running().saturating_sub(running).saturating_sub(app)
    };
    let noticed = std::sync::OnceLock::new();
    let checked = busy.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let past = match limit {
            Limit::Wall(limit) => started.elapsed() > limit,
            Limit::Busy(limit) => checked() > limit,
        };
        if past {
            late.store(true, Ordering::Relaxed);
        }
        late.load(Ordering::Relaxed) || stopped_long_enough(&flag, &noticed)
    })));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let result = context.with(|ctx| {
        let result = evaluate(&ctx, modules, entry, export, arguments, data, host);
        if stop.load(Ordering::Relaxed) && result.is_err() {
            return Err("cancelled".to_owned());
        }
        if timed_out.load(Ordering::Relaxed) {
            return Err(limit.ended());
        }
        result.map_err(|error| describe(&ctx, error))
    });
    let spent = [started.elapsed(), Duration::from_nanos(waited.load(Ordering::Relaxed)), busy()];
    timed(entry, export, spent, result.is_ok());
    result
}

fn micros(spent: Duration) -> u64 {
    u64::try_from(spent.as_micros()).unwrap_or(u64::MAX)
}

fn timed(entry: &str, export: &str, [spent, waited, busy]: [Duration; 3], ok: bool) {
    tracing::event!(
        target: "timing", tracing::Level::DEBUG,
        timing = "script.run",
        script.entry = entry,
        script.export = export,
        duration_us = micros(spent),
        waited_us = micros(waited),
        busy_us = micros(busy),
        outcome = if ok { "success" } else { "failure" },
        "timing"
    );
}

const STOP_GRACE: Duration = Duration::from_millis(250);

fn stopped_long_enough(flag: &AtomicBool, noticed: &std::sync::OnceLock<Instant>) -> bool {
    flag.load(Ordering::Relaxed) && noticed.get_or_init(Instant::now).elapsed() > STOP_GRACE
}

fn evaluate<'js>(
    ctx: &Ctx<'js>,
    modules: &[(String, String)],
    entry: &str,
    export: &str,
    arguments: &[Value],
    data: &Value,
    host: Arc<dyn Host>,
) -> rquickjs::Result<Value> {
    bridged(ctx, host)?;
    let module = evaluated_entry(ctx, modules, entry)?;
    called(ctx, &module, export, arguments, data)
}

pub(crate) fn bridged(ctx: &Ctx<'_>, host: Arc<dyn Host>) -> rquickjs::Result<()> {
    let bridge = Function::new(ctx.clone(), move |function: String, arguments: String| -> String {
        let arguments = serde_json::from_str(&arguments).unwrap_or(Value::Null);
        let answer = match host.call(&function, arguments) {
            Ok(value) => serde_json::json!({ "ok": value }),
            Err(error) => serde_json::json!({ "error": error }),
        };
        answer.to_string()
    })?;
    ctx.globals().set("__host", bridge)?;
    ctx.eval::<(), _>(PRELUDE)
}

pub(crate) fn called<'js>(
    ctx: &Ctx<'js>,
    module: &Module<'js, rquickjs::module::Evaluated>,
    export: &str,
    arguments: &[Value],
    data: &Value,
) -> rquickjs::Result<Value> {
    let mut path = export.split('.');
    let mut value: JsValue = module.get(path.next().unwrap_or(export))?;
    for key in path {
        let object = value.as_object().ok_or_else(|| rquickjs::Error::new_from_js("value", "object"))?.clone();
        value = object.get(key)?;
    }
    let Some(function) = value.as_function().cloned() else {
        return js_to_json(ctx, value);
    };
    let make: Function = ctx.globals().get("__ctx")?;
    let context: JsValue = make.call((json_to_js(ctx, data)?,))?;
    let mut list = rquickjs::function::Args::new(ctx.clone(), arguments.len() + 1);
    for argument in arguments {
        list.push_arg(json_to_js(ctx, argument)?)?;
    }
    list.push_arg(context)?;
    let mut value: JsValue = function.call_arg(list)?;
    if let Some(promise) = value.as_promise() {
        value = promise.clone().finish::<JsValue>()?;
    }
    js_to_json(ctx, value)
}

fn single(name: &str, source: &str) -> Result<Vec<(String, String)>, String> {
    Ok(vec![(name.to_owned(), typescript::plain(name, source)?)])
}

pub(crate) fn evaluated_entry<'js>(
    ctx: &Ctx<'js>,
    modules: &[(String, String)],
    entry: &str,
) -> rquickjs::Result<Module<'js, rquickjs::module::Evaluated>> {
    let mut main = None;
    for (name, source) in modules {
        let declared = Module::declare(ctx.clone(), name.as_str(), source.as_str())?;
        if name == entry {
            main = Some(declared);
        }
    }
    let main = main.ok_or_else(|| rquickjs::Error::new_from_js("entry", "module"))?;
    let (module, done) = main.eval()?;
    done.finish::<()>()?;
    Ok(module)
}

fn inspected<T>(
    modules: &[(String, String)],
    entry: &str,
    export: &str,
    read: impl for<'js> FnOnce(&Ctx<'js>, JsValue<'js>) -> rquickjs::Result<T>,
) -> Result<T, String> {
    on_its_own_stack(|| {
        let runtime = runtime().map_err(|error| error.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(5);
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
        let context = Context::full(&runtime).map_err(|error| error.to_string())?;
        context.with(|ctx| {
            let evaluated = (|| {
                let module = evaluated_entry(&ctx, modules, entry)?;
                let mut path = export.split('.');
                let mut value: JsValue = module.get(path.next().unwrap_or(export))?;
                for key in path {
                    let Some(object) = value.as_object().cloned() else {
                        value = JsValue::new_undefined(ctx.clone());
                        break;
                    };
                    value = object.get(key)?;
                }
                read(&ctx, value)
            })();
            evaluated.map_err(|error| describe(&ctx, error))
        })
    })
}

pub fn exported(name: &str, source: &str, export: &str) -> Result<Value, String> {
    exported_in(&single(name, source)?, name, export)
}

pub fn exported_in(modules: &[(String, String)], entry: &str, export: &str) -> Result<Value, String> {
    inspected(modules, entry, export, js_to_json)
}

const OUTLINE: &str =
    r#"(value) => JSON.stringify(value, (key, item) => typeof item === 'function' ? { "$function": true } : item)"#;

pub fn outline(name: &str, source: &str, export: &str) -> Result<Value, String> {
    outline_in(&single(name, source)?, name, export)
}

pub fn outline_in(modules: &[(String, String)], entry: &str, export: &str) -> Result<Value, String> {
    let text = inspected(modules, entry, export, |ctx, value| {
        let shape: Function = ctx.eval(OUTLINE)?;
        shape.call::<_, Option<String>>((value,))
    })?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null))
}

const EMPTY_FUNCTION: &str = r"(value) => typeof value === 'function'
  && /^(async\s*)?(function\s*[\w$]*\s*)?\([^)]*\)\s*(=>\s*)?\{\s*\}$/.test(value.toString().trim())";

pub fn empty_function(name: &str, source: &str, export: &str) -> bool {
    single(name, source).is_ok_and(|modules| empty_function_in(&modules, name, export))
}

pub fn empty_function_in(modules: &[(String, String)], entry: &str, export: &str) -> bool {
    let found = inspected(modules, entry, export, |ctx, value| {
        let check: Function = ctx.eval(EMPTY_FUNCTION)?;
        check.call::<_, bool>((value,))
    });
    found.unwrap_or(false)
}

pub fn exports(name: &str, source: &str, export: &str) -> bool {
    single(name, source).is_ok_and(|modules| exports_in(&modules, name, export))
}

pub fn exports_in(modules: &[(String, String)], entry: &str, export: &str) -> bool {
    inspected(modules, entry, export, |_, value| Ok(!value.is_undefined())).unwrap_or(false)
}

fn json_to_js<'js>(ctx: &Ctx<'js>, value: &Value) -> rquickjs::Result<JsValue<'js>> {
    ctx.json_parse(value.to_string())
}

fn js_to_json<'js>(ctx: &Ctx<'js>, value: JsValue<'js>) -> rquickjs::Result<Value> {
    if value.is_undefined() {
        return Ok(Value::Null);
    }
    let text = ctx.json_stringify(value)?.map(|text| text.to_string()).transpose()?.unwrap_or_default();
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

pub(crate) fn describe(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    if matches!(error, rquickjs::Error::Exception) {
        let caught = ctx.catch();
        if let Some(exception) = caught.as_exception() {
            return format!(
                "{}{}",
                exception.message().unwrap_or_default(),
                exception.stack().map(|stack| format!("\n{stack}")).unwrap_or_default()
            );
        }
        return format!("{caught:?}");
    }
    error.to_string()
}

#[cfg(test)]
mod tests;
