use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use domain::workflow::ItemId;
use serde_json::Value;
use server::{Answer, OrchestratorEvent, Told};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::remote::Remote;
use crate::servers::{self, Where};
use crate::seen::{Asked, Seen, ended_with, step_label};
use crate::trace::{Style, Trace};

type Out = Trace<std::io::Stdout>;

pub struct Run<'a> {
    pub name: &'a str,
    pub item: Value,
    pub cwd: Option<PathBuf>,
    pub model: Option<&'a str>,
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

pub fn workflow(run: Run<'_>, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let folder = match &run.cwd {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    let folder = std::fs::canonicalize(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let open = crate::instance::address(data).is_some();
    let api = servers::reach_from(place, data, &folder)?;
    if run.cwd.is_some() && (open || !api.here) {
        return Err(format!("-C does not apply while {} is open: the run happens in its own folder", brand::NAME));
    }
    finish(remotely(run, Remote::of(api)))
}

async fn remotely(run: Run<'_>, remote: Remote) -> Result<ExitCode, String> {
    let id = remote.start(run.name, run.item, run.model).await?;
    let mut out = Trace::new(std::io::stdout(), Style::Log, std::io::stdout().is_terminal());
    out.line("", &format!("running {} as item {id} at {}", run.name, remote.base()));
    let (sender, receiver) = unbounded_channel();
    let streaming = remote.clone();
    let followed = id.clone();
    tokio::spawn(async move {
        if let Err(error) = streaming.follow(&followed, sender).await {
            tracing::warn!(%error, "the item's events stopped coming");
        }
    });
    follow(receiver, &remote, &id, &mut out).await
}

async fn follow(
    mut told: UnboundedReceiver<Told>,
    driver: &Remote,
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
    driver: &Remote,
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
    driver: &Remote,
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

async fn humans(driver: &Remote, id: &ItemId, seen: &mut Seen, out: &mut Out) -> Result<Option<ExitCode>, String> {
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
