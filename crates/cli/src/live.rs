use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use app::EngineEvent;
use domain::RunId;
use domain::effect::{Effect, EffectOutcome};
use domain::workflow::{Ending, ItemId, StepState, WorkItem};
use serde_json::Value;
use server::{Kernel, OrchestratorEvent};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::instance::Instance;
use crate::trace::{Style, Trace, short};

type Out = Trace<std::io::Stdout>;

pub fn workflow(name: &str, item: Value, cwd: Option<PathBuf>, model: Option<&str>) -> Result<ExitCode, String> {
    let data = crate::data_dir()?;
    let held = match crate::instance::claim(&data).map_err(|error| format!("{}: {error}", data.display()))? {
        Instance::Ours(held) => held,
        Instance::Running(url) => {
            let at = url.map(|url| format!(" at {url}")).unwrap_or_default();
            return Err(format!(
                "{} is running{at}; a real run from here needs it stopped (or rehearse with --fixtures)",
                brand::NAME
            ));
        }
    };
    let repo = match cwd {
        Some(dir) => dir,
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    let repo = std::fs::canonicalize(&repo).map_err(|error| format!("{}: {error}", repo.display()))?;
    let runtime =
        tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| error.to_string())?;
    let ended = runtime.block_on(watched(name, item, data, repo, model));
    app::stop_provider_processes();
    drop(held);
    ended
}

async fn watched(
    name: &str,
    item: Value,
    data: PathBuf,
    repo: PathBuf,
    model: Option<&str>,
) -> Result<ExitCode, String> {
    let (sender, mut engine) = tokio::sync::mpsc::unbounded_channel::<(RunId, EngineEvent)>();
    let watcher: app::Watcher = Arc::new(move |run, event: &EngineEvent| {
        let _ = sender.send((run, event.clone()));
    });
    let headless = server::Headless::start(data, repo, watcher, model).await?;
    let kernel = headless.kernel();
    if !kernel.workflows().iter().any(|known| known == name) {
        let known = kernel.workflows().join(", ");
        return Err(format!(
            "there is no workflow called {name}; link its folder with `{} link`. Known: {known}",
            brand::COMMAND
        ));
    }
    let mut events = kernel.subscribe();
    let id = kernel.create_item(name, item).map_err(|error| error.to_string())?;
    let mut out = Trace::new(std::io::stdout(), Style::Log, std::io::stdout().is_terminal());
    out.line("", &format!("running {name} as item {id}"));
    let mut seen = Seen::default();
    loop {
        tokio::select! {
            Some((run, event)) = engine.recv() => seen.engine(&mut out, run, &event),
            told = events.recv() => match told {
                Ok(event) => {
                    if let Some(code) = orchestrated(kernel, &id, event, &mut seen, &mut out).await? {
                        return Ok(code);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => seen.item(kernel, &id, &mut out),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Err("the kernel stopped".into()),
            },
            _ = tokio::signal::ctrl_c() => {
                let _ = kernel.cancel(&id);
                out.line("", "cancelled; the item stays in the app's history");
                return Ok(ExitCode::FAILURE);
            }
        }
        drain(&mut engine, &mut seen, &mut out);
    }
}

fn drain(engine: &mut UnboundedReceiver<(RunId, EngineEvent)>, seen: &mut Seen, out: &mut Out) {
    while let Ok((run, event)) = engine.try_recv() {
        seen.engine(out, run, &event);
    }
}

async fn orchestrated(
    kernel: &Kernel,
    id: &ItemId,
    event: OrchestratorEvent,
    seen: &mut Seen,
    out: &mut Out,
) -> Result<Option<ExitCode>, String> {
    match event {
        OrchestratorEvent::ItemChanged { item, .. } if &item == id => {
            seen.item(kernel, id, out);
            for (step, view) in std::mem::take(&mut seen.waiting) {
                out.close();
                let answered =
                    tokio::task::spawn_blocking(move || crate::ask::human(&view, &mut crate::ask::read_line))
                        .await
                        .map_err(|error| error.to_string())?;
                match answered {
                    Some((action, payload)) => {
                        kernel.human_input(id, &step, &action, payload).map_err(|error| error.to_string())?
                    }
                    None => {
                        out.line(
                            &format!("[{}] ", step_label(&step)),
                            "left waiting; the app picks the item up when it starts",
                        );
                        return Ok(Some(ExitCode::SUCCESS));
                    }
                }
            }
        }
        OrchestratorEvent::Session { item, step, session } if &item == id => seen.session(step, session),
        OrchestratorEvent::Asked { item, step, ask, .. } if &item == id => {
            out.close();
            out.line(&format!("[{}] ", step_label(&step)), "asks:");
            let asked = ask.clone();
            let decision = tokio::task::spawn_blocking(move || crate::ask::decide(&asked))
                .await
                .map_err(|error| error.to_string())?;
            kernel.answer_ask(&ask.id, &decision).map_err(|error| error.to_string())?;
        }
        OrchestratorEvent::ItemEnded { item } if &item == id => {
            seen.item(kernel, id, out);
            out.close();
            return Ok(Some(finished(kernel, id)));
        }
        _ => {}
    }
    Ok(None)
}

fn finished(kernel: &Kernel, id: &ItemId) -> ExitCode {
    let (passed, said) = ended_with(kernel.item(id).ok().flatten().and_then(|item| item.ending));
    if passed {
        println!("{said}");
        ExitCode::SUCCESS
    } else {
        eprintln!("{said}");
        ExitCode::FAILURE
    }
}

pub fn ended_with(ending: Option<Ending>) -> (bool, String) {
    match ending {
        Some(Ending::Finished { output, .. }) => (true, serde_json::to_string_pretty(&output).unwrap_or_default()),
        Some(Ending::Cancelled { reason }) => (false, format!("cancelled: {reason}")),
        None => (false, "the item ended without an outcome".to_owned()),
    }
}

#[derive(Default)]
pub struct Seen {
    requested: HashSet<String>,
    settled: HashSet<String>,
    steps: HashMap<String, StepState>,
    sessions: HashMap<String, String>,
    runs: HashMap<RunId, String>,
    waiting: Vec<(String, Value)>,
}

pub fn effect_named(effect: &Effect) -> String {
    match effect {
        Effect::AgentRun { agent, .. } => format!("agent {agent}"),
        Effect::Exec { command, .. } => format!("exec {}", short(command)),
        Effect::ConnectorCall(call) => format!("call {}.{}", call.capability, call.action),
        Effect::WaitPoll { call, .. } => format!("poll {}.{}", call.capability, call.action),
        Effect::WaitHuman { .. } => "waits for a person".to_owned(),
        other => serde_json::to_value(other)
            .ok()
            .and_then(|value| value["type"].as_str().map(str::to_owned))
            .unwrap_or_default(),
    }
}

pub fn step_label(step: &str) -> &str {
    if step.is_empty() { "item" } else { step }
}

pub fn numbered(key: &domain::effect::IdempotencyKey) -> String {
    let step = step_label(&key.step);
    if key.attempt > 1 { format!("{step}#{} (try {})", key.seq, key.attempt) } else { format!("{step}#{}", key.seq) }
}

pub fn outcome_said(outcome: &EffectOutcome) -> String {
    match outcome {
        EffectOutcome::Ok { value } => format!("ok {}", short(&value.to_string())),
        EffectOutcome::Failed { message, .. } => format!("failed {}", short(message)),
        EffectOutcome::TimedOut => "timed out".to_owned(),
        EffectOutcome::Cancelled => "cancelled".to_owned(),
    }
}

impl Seen {
    fn session(&mut self, step: String, session: String) {
        for label in self.runs.values_mut() {
            if *label == session {
                label.clone_from(&step);
            }
        }
        self.sessions.insert(session, step);
    }

    fn engine(&mut self, out: &mut Out, run: RunId, event: &EngineEvent) {
        if let EngineEvent::SessionStarted(session) = event {
            let label = self.sessions.get(&session.0).cloned().unwrap_or_else(|| session.0.clone());
            self.runs.insert(run, label);
        }
        let label = self.runs.get(&run).map_or_else(String::new, |label| format!("[{label}] "));
        out.event(&label, event);
    }

    fn item(&mut self, kernel: &Kernel, id: &ItemId, out: &mut Out) {
        if let Ok(Some(item)) = kernel.item(id) {
            for line in self.changes(&item) {
                out.line("", &line);
            }
        }
    }

    pub fn changes(&mut self, item: &WorkItem) -> Vec<String> {
        let mut lines = Vec::new();
        for step in &item.steps {
            if self.steps.get(&step.id) != Some(&step.state) {
                self.steps.insert(step.id.clone(), step.state);
                if step.state == StepState::WaitingHuman {
                    self.waiting.push((step.id.clone(), step.view.clone()));
                }
                lines.push(format!("[{}] {:?}", step_label(&step.id), step.state).to_lowercase());
            }
        }
        for (key, entry) in &item.effects {
            let shown = numbered(&entry.request.key);
            if self.requested.insert(key.clone()) {
                lines.push(format!("→ {shown} {}", effect_named(&entry.request.effect)));
            }
            if let Some(outcome) = &entry.outcome
                && self.settled.insert(key.clone())
            {
                lines.push(format!("← {shown} {}", outcome_said(outcome)));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use domain::effect::{EffectRequest, IdempotencyKey};
    use domain::workflow::{EffectEntry, StepRun};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_finished_item_prints_its_output_and_a_cancelled_one_its_reason() {
        let finished = Ending::Finished { output: json!({ "ok": true }), delivered: None };
        assert_eq!(ended_with(Some(finished)), (true, "{\n  \"ok\": true\n}".to_owned()));
        assert_eq!(ended_with(Some(Ending::Cancelled { reason: "parou".into() })), (false, "cancelled: parou".to_owned()));
        assert!(!ended_with(None).0);
    }

    #[test]
    fn each_step_and_effect_is_told_once_when_it_starts_and_once_when_it_settles() {
        let mut item = WorkItem::default();
        item.steps.push(StepRun { id: "plan".into(), state: StepState::Running, ..Default::default() });
        let request = EffectRequest::new(
            IdempotencyKey::new("i", "plan", None, 1, 1),
            Effect::AgentRun { agent: "planner".into(), input: json!({}) },
        );
        item.effects.insert("1".into(), EffectEntry { request, outcome: None, progress: Value::Null });
        let mut seen = Seen::default();
        assert_eq!(seen.changes(&item), ["[plan] running", "→ plan#1 agent planner"]);
        assert!(seen.changes(&item).is_empty());
        if let Some(entry) = item.effects.get_mut("1") {
            entry.outcome = Some(EffectOutcome::Ok { value: json!({ "text": "feito" }) });
        }
        item.steps[0].state = StepState::Passed;
        assert_eq!(seen.changes(&item), ["[plan] passed", r#"← plan#1 ok {"text":"feito"}"#]);
    }
}
