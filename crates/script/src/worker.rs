use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Module};
use serde_json::Value;

use crate::Host;

type Answer = Result<Value, String>;

struct Job {
    export: String,
    arguments: Vec<Value>,
    answer: mpsc::Sender<Answer>,
}

#[derive(Debug)]
pub struct Worker {
    jobs: mpsc::Sender<Job>,
}

#[derive(Clone)]
pub struct Loaded {
    pub modules: Arc<Vec<(String, String)>>,
    pub entry: String,
    pub data: Value,
    pub host: Arc<dyn Host>,
    pub busy: Duration,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded").field("entry", &self.entry).finish_non_exhaustive()
    }
}

impl Worker {
    pub fn start(loaded: Loaded) -> Result<Self, String> {
        let (jobs, waiting) = mpsc::channel::<Job>();
        let (ready, started) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("script-worker".into())
            .stack_size(crate::MOST_STACK + crate::BEYOND_THE_LIMIT)
            .spawn(move || serve(&loaded, &waiting, &ready))
            .map_err(|error| error.to_string())?;
        started.recv().map_err(|error| error.to_string())??;
        Ok(Self { jobs })
    }

    pub fn call(&self, export: &str, arguments: Vec<Value>) -> Answer {
        let (answer, answered) = mpsc::channel();
        let job = Job { export: export.to_owned(), arguments, answer };
        self.jobs.send(job).map_err(|_| "the script worker stopped".to_owned())?;
        answered.recv().map_err(|_| "the script worker stopped".to_owned())?
    }
}

fn serve(loaded: &Loaded, waiting: &mpsc::Receiver<Job>, ready: &mpsc::Sender<Result<(), String>>) {
    let runtime = match crate::runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let began: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let watched = Arc::clone(&began);
    let busy = loaded.busy;
    runtime.set_interrupt_handler(Some(Box::new(move || {
        watched.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|began| began.elapsed() > busy)
    })));
    let context = match Context::full(&runtime) {
        Ok(context) => context,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    context.with(|ctx| {
        let module = match prepared(&ctx, loaded) {
            Ok(module) => module,
            Err(error) => {
                let _ = ready.send(Err(crate::describe(&ctx, error)));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        while let Ok(job) = waiting.recv() {
            *began.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            let answer = crate::called(&ctx, &module, &job.export, &job.arguments, &loaded.data)
                .map_err(|error| crate::describe(&ctx, error));
            *began.lock().unwrap_or_else(PoisonError::into_inner) = None;
            let _ = job.answer.send(answer);
        }
    });
}

fn prepared<'js>(ctx: &Ctx<'js>, loaded: &Loaded) -> rquickjs::Result<Module<'js, rquickjs::module::Evaluated>> {
    crate::bridged(ctx, Arc::clone(&loaded.host))?;
    crate::evaluated_entry(ctx, &loaded.modules, &loaded.entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Host for Echo {
        fn call(&self, function: &str, arguments: Value) -> Result<Value, String> {
            Ok(serde_json::json!({ "function": function, "arguments": arguments }))
        }
    }

    fn started(source: &str) -> Result<Worker, String> {
        let modules = Arc::new(vec![("main.js".to_owned(), source.to_owned())]);
        let host: Arc<dyn Host> = Arc::new(Echo);
        let data = serde_json::json!({ "seed": 2 });
        Worker::start(Loaded { modules, entry: "main.js".into(), data, host, busy: Duration::from_millis(300) })
    }

    #[test]
    fn a_worker_loads_its_modules_once_and_answers_every_call() {
        let source = "let count = 0;\nexport function add(input, ctx) { count += input.by; return { count, seed: ctx.seed, asked: ctx.call('x', 1) }; }";
        let worker = started(source).unwrap_or_else(|error| panic!("{error}"));
        let first = worker.call("add", vec![serde_json::json!({ "by": 1 })]);
        let second = worker.call("add", vec![serde_json::json!({ "by": 2 })]);
        assert_eq!(first.map(|value| value["count"].clone()), Ok(serde_json::json!(1)));
        let second = second.unwrap_or_default();
        assert_eq!((second["count"].clone(), second["seed"].clone()), (serde_json::json!(3), serde_json::json!(2)));
        assert_eq!(second["asked"]["function"], "x");
    }

    #[test]
    fn a_call_that_throws_or_spins_fails_alone_and_the_worker_goes_on() {
        let source = "export const boom = () => { throw new Error('no'); };\nexport const spin = () => { for (;;) {} };\nexport const fine = () => 7;";
        let worker = started(source).unwrap_or_else(|error| panic!("{error}"));
        assert!(worker.call("boom", Vec::new()).is_err_and(|error| error.contains("no")));
        assert!(worker.call("spin", Vec::new()).is_err());
        assert_eq!(worker.call("fine", Vec::new()), Ok(serde_json::json!(7)));
        assert!(started("export const = ;").is_err(), "a module that does not load is refused at once");
    }
}
