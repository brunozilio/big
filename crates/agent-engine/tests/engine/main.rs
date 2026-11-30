#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod accounts;
mod agents;
mod anchors;
mod brand_only;
mod checkpoints;
mod crash;
mod headless;
mod inbox;
mod live_sessions;
mod mcp;
mod memory_edits;
mod model_roles;
mod plugins;
mod prompt_hooks;
mod purposes;
mod runs;
mod scripts;
mod session_hold;
mod sessions;
mod stable_prompt;
mod steering;
mod trace;
mod web_search;

use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, unbounded};

use agent_engine::model::scripted::ScriptedModel;
use agent_engine::model::{ModelApi, ModelError};
use agent_engine::{AgentEngine, ApiSource, Engine};
use domain::{EngineEvent, ModelOption, PromptRequest, RunId};

struct Source(Mutex<Vec<Arc<ScriptedModel>>>);

impl ApiSource for Source {
    fn api(&self, _request: &PromptRequest) -> Result<Arc<dyn ModelApi>, ModelError> {
        let mut models = self.0.lock().expect("models");
        if models.is_empty() {
            return Err(ModelError::Unauthorized("no account connected".into()));
        }
        Ok(models.remove(0))
    }
}

fn start(engine: &Engine, request: &PromptRequest) -> Receiver<EngineEvent> {
    start_with_handle(engine, request).0
}

fn start_with_handle(
    engine: &Engine,
    request: &PromptRequest,
) -> (Receiver<EngineEvent>, Box<dyn agent_engine::RunHandle>) {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().expect("home")).path().to_path_buf();
    let mut request = request.clone();
    let extensions = request.host.extensions.get_or_insert_with(Default::default);
    extensions.home.get_or_insert(home);
    let request = &request;
    let (send, receive) = unbounded();
    let send = Mutex::new(send);
    let sink = Arc::new(move |_run: RunId, event: EngineEvent| {
        let _ = send.lock().expect("send").send(event);
    });
    let handle = engine.start(RunId::new(), request, sink).expect("start");
    (receive, handle)
}

fn finish(events: &Receiver<EngineEvent>) -> Vec<EngineEvent> {
    let mut seen = Vec::new();
    while let Ok(event) = events.recv() {
        let terminal = event.is_terminal();
        seen.push(event);
        if terminal {
            break;
        }
    }
    seen
}

fn awaited<T>(events: &Receiver<EngineEvent>, wanted: impl Fn(EngineEvent) -> Option<T>) -> Option<T> {
    while let Ok(event) = events.recv() {
        let terminal = event.is_terminal();
        if let Some(found) = wanted(event) {
            return Some(found);
        }
        if terminal {
            return None;
        }
    }
    None
}

fn model() -> ModelOption {
    ModelOption::new("acme-opus-5-5", "Opus 5.5")
}

fn led_by(agent: &str, mut request: PromptRequest) -> PromptRequest {
    request.session.agent = Some(domain::MainAgentSpec { name: agent.into(), definition: None });
    request
}

fn asked_in(dir: &std::path::Path, prompt: &str) -> PromptRequest {
    PromptRequest::plain(dir.into(), prompt, model())
}
