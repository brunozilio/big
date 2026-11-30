use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use app::EngineEvent;
use domain::workflow::ItemId;
use domain::{AskId, Decision};
use futures_util::StreamExt;
use serde_json::Value;
use server::{Answer, Kernel, OrchestratorEvent, Told};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::instance::Instance;
use crate::remote::Remote;
use crate::seen::{Asked, Seen, ended_with, step_label};
use crate::trace::{Style, Trace};

type Out = Trace<std::io::Stdout>;

pub struct Run<'a> {
    pub name: &'a str,
    pub item: Value,
    pub cwd: Option<PathBuf>,
    pub model: Option<&'a str>,
}

enum Driver<'a> {
    Local(&'a Kernel),
    Remote(Remote),
}

impl Driver<'_> {
    async fn answer(&self, ask: &AskId, decision: &Decision) -> Result<(), String> {
        match self {
            Driver::Local(kernel) => kernel.answer_ask(ask, decision).map_err(|error| error.to_string()),
            Driver::Remote(remote) => remote.answer(ask, decision).await,
        }
    }

    async fn human(&self, id: &ItemId, answer: &Answer<'_>) -> Result<(), String> {
        match self {
            Driver::Local(kernel) => kernel.answer(id, answer).map_err(|error| error.to_string()),
            Driver::Remote(remote) => remote.human(id, answer).await,
        }
    }

    async fn cancel(&self, id: &ItemId) -> Result<(), String> {
        match self {
            Driver::Local(kernel) => kernel.cancel(id).map_err(|error| error.to_string()),
            Driver::Remote(remote) => remote.cancel(id).await,
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| error.to_string())
}

fn finish<T>(work: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = runtime()?;
    let ended = runtime.block_on(work);
    runtime.shutdown_background();
    ended
}

pub fn workflow(run: Run<'_>) -> Result<ExitCode, String> {
    let data = crate::data_dir()?;
    match crate::instance::claim(&data).map_err(|error| format!("{}: {error}", data.display()))? {
        Instance::Ours(held) => {
            let repo = match &run.cwd {
                Some(dir) => dir.clone(),
                None => std::env::current_dir().map_err(|error| error.to_string())?,
            };
            let repo = std::fs::canonicalize(&repo).map_err(|error| format!("{}: {error}", repo.display()))?;
            let ended = finish(local(run, data, repo));
            app::stop_provider_processes();
            drop(held);
            ended
        }
        Instance::Running(Some(url)) => {
            if run.cwd.is_some() {
                return Err(format!("-C does not apply while {} is open: the run happens in its own folder", brand::NAME));
            }
            let remote = Remote::at(&url, &data)?;
            finish(remotely(run, remote, &url))
        }
        Instance::Running(None) => Err(format!("{} is starting on this computer; try again in a moment", brand::NAME)),
    }
}

pub fn reload() -> Result<ExitCode, String> {
    let data = crate::data_dir()?;
    match crate::instance::claim(&data).map_err(|error| format!("{}: {error}", data.display()))? {
        Instance::Running(Some(url)) => {
            let reloaded = runtime()?.block_on(Remote::at(&url, &data)?.reload())?;
            println!("{reloaded}");
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            println!("{} is not running; it loads the content when it starts", brand::NAME);
            Ok(ExitCode::SUCCESS)
        }
    }
}

async fn remotely(run: Run<'_>, remote: Remote, url: &str) -> Result<ExitCode, String> {
    let id = remote.start(run.name, run.item, run.model).await?;
    let mut out = Trace::new(std::io::stdout(), Style::Log, std::io::stdout().is_terminal());
    out.line("", &format!("running {} as item {id} in the app at {url}", run.name));
    let (sender, receiver) = unbounded_channel();
    let streaming = remote.clone();
    let followed = id.clone();
    tokio::spawn(async move {
        if let Err(error) = streaming.follow(&followed, sender).await {
            tracing::warn!(%error, "the item's events stopped coming");
        }
    });
    follow(receiver, &Driver::Remote(remote), &id, &mut out).await
}

fn forward_kernel(kernel: &Kernel, id: &ItemId, sender: UnboundedSender<Told>) {
    let followed = server::followed(kernel.clone(), id.clone());
    tokio::spawn(async move {
        let mut followed = std::pin::pin!(followed);
        while let Some(told) = followed.next().await {
            if sender.send(told).is_err() {
                return;
            }
        }
    });
}

async fn local(run: Run<'_>, data: PathBuf, repo: PathBuf) -> Result<ExitCode, String> {
    let (sender, receiver) = unbounded_channel::<Told>();
    let engine = sender.clone();
    let watcher: app::Watcher = Arc::new(move |run, event: &EngineEvent| {
        let _ = engine.send(Told::Engine { run, event: event.clone() });
    });
    let headless = server::Headless::start(data, repo, watcher).await?;
    let kernel = headless.kernel();
    if !kernel.workflows().iter().any(|known| known == run.name) {
        let known = kernel.workflows().join(", ");
        return Err(format!(
            "there is no workflow called {}; link its folder with `{} link`. Known: {known}",
            run.name,
            brand::COMMAND
        ));
    }
    let mut item = run.item;
    if let (Some(wanted), Some(fields)) = (run.model, item.as_object_mut()) {
        fields.insert("model".to_owned(), Value::String(headless.model_id(wanted)?));
    }
    let id = kernel.create_item(run.name, item).map_err(|error| error.to_string())?;
    forward_kernel(kernel, &id, sender);
    let mut out = Trace::new(std::io::stdout(), Style::Log, std::io::stdout().is_terminal());
    out.line("", &format!("running {} as item {id}", run.name));
    follow(receiver, &Driver::Local(kernel), &id, &mut out).await
}

async fn follow(
    mut told: UnboundedReceiver<Told>,
    driver: &Driver<'_>,
    id: &ItemId,
    out: &mut Out,
) -> Result<ExitCode, String> {
    let mut seen = Seen::default();
    let ended = tokio::select! {
        ended = until_ended(&mut told, driver, id, &mut seen, out) => Some(ended),
        _ = tokio::signal::ctrl_c() => None,
    };
    match ended {
        Some(ended) => ended,
        None => {
            driver.cancel(id).await?;
            out.line("", "cancelled; the item stays in the app's history");
            Ok(ExitCode::FAILURE)
        }
    }
}

async fn until_ended(
    told: &mut UnboundedReceiver<Told>,
    driver: &Driver<'_>,
    id: &ItemId,
    seen: &mut Seen,
    out: &mut Out,
) -> Result<ExitCode, String> {
    while let Some(next) = told.recv().await {
        if let Some(code) = handled(next, driver, id, seen, out).await? {
            return Ok(code);
        }
    }
    out.close();
    Err("the item's events stopped before it ended".into())
}

async fn handled(
    next: Told,
    driver: &Driver<'_>,
    id: &ItemId,
    seen: &mut Seen,
    out: &mut Out,
) -> Result<Option<ExitCode>, String> {
    match next {
        Told::Engine { run, event } => seen.engine(out, run, &event),
        Told::Item { item } => {
            for line in seen.changes(&item) {
                out.line("", &line);
            }
            return humans(driver, id, seen, out).await;
        }
        Told::Kernel { event: OrchestratorEvent::Session { step, session, .. } } => seen.session(out, step, session),
        Told::Kernel { event: OrchestratorEvent::Asked { step, ask, .. } } => {
            if !seen.asked.insert(ask.id.0.clone()) {
                return Ok(None);
            }
            out.line(&format!("[{}] ", step_label(&step)), "asks:");
            let asked = ask.clone();
            let decision = tokio::task::spawn_blocking(move || crate::ask::decide(&asked))
                .await
                .map_err(|error| error.to_string())?;
            if let Err(error) = driver.answer(&ask.id, &decision).await {
                out.line("", &format!("the answer was not taken: {error}"));
            }
        }
        Told::Kernel { event: OrchestratorEvent::ItemEnded { .. } } => {
            out.close();
            let (passed, said) = ended_with(seen.last.take().and_then(|item| item.ending));
            if passed {
                println!("{said}");
            } else {
                eprintln!("{said}");
            }
            return Ok(Some(if passed { ExitCode::SUCCESS } else { ExitCode::FAILURE }));
        }
        Told::Kernel { .. } => {}
    }
    Ok(None)
}

async fn humans(driver: &Driver<'_>, id: &ItemId, seen: &mut Seen, out: &mut Out) -> Result<Option<ExitCode>, String> {
    for Asked { step, asked, view } in std::mem::take(&mut seen.waiting) {
        out.close();
        let answered = tokio::task::spawn_blocking(move || crate::ask::human(&view, &mut crate::ask::read_line))
            .await
            .map_err(|error| error.to_string())?;
        match answered {
            Some((action, payload)) => {
                let answer =
                    Answer { step: &step, asked: asked.as_deref(), action: &action, payload: &payload, by: "human" };
                if let Err(error) = driver.human(id, &answer).await {
                    out.line("", &format!("the answer was not taken: {error}"));
                }
            }
            None => {
                out.line(&format!("[{}] ", step_label(&step)), "left waiting; answer it in the app");
                return Ok(Some(ExitCode::SUCCESS));
            }
        }
    }
    Ok(None)
}
