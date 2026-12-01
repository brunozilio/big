mod audit;
pub(crate) mod date;
mod job;
mod live;
mod phases;
mod record;
mod rewind;
pub(crate) mod roles;
mod sent;
mod session;
mod small_model;
pub use roles::of_chore as chore_roles;
pub use small_model::{Chore, pick as pick_small_model};
mod snapshot;
mod stop;
mod task;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use self::job::Job;
use crate::boundary::{AgentEngine, EngineError, EventSink, RunGate, RunHandle};
use crate::control::Control;
use crate::model::http::{Http, NetHttp};
use crate::model::{ModelApi, ModelError};
use crate::sessions::Sessions;
use crate::tools::Workspace;
use domain::{Decision, EngineEvent, ModelOption, PermissionMode, PromptRequest, RunId};

const MAX_OUTPUT: u32 = 64_000;

pub trait ApiSource: Send + Sync {
    fn api(&self, request: &PromptRequest) -> Result<Arc<dyn ModelApi>, ModelError>;

    fn catalog(&self, _request: &PromptRequest) -> Vec<ModelOption> {
        Vec::new()
    }

    fn searcher(&self, _request: &PromptRequest) -> Option<Arc<dyn crate::model::Searcher>> {
        None
    }
}

pub struct Engine {
    source: Arc<dyn ApiSource>,
    sessions: Arc<dyn Sessions>,
    mcp: Arc<dyn Http>,
    plugins: crate::plugins::Host,
    pointers: Option<crate::tools::ContextPointers>,
    history: Option<crate::history::HostHistory>,
    boards: Option<crate::tools::kept::HostBoards>,
    folders: Option<crate::tools::kept::HostFolders>,
    spoken: Option<crate::tools::kept::HostSpoken>,
    launch: crate::tools::Launch,
    live: Arc<live::LiveSessions>,
    runtime: Result<tokio::runtime::Handle, String>,
    redactor: Arc<domain::redact::Redactor>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

impl Engine {
    pub fn new(source: Arc<dyn ApiSource>, sessions: Arc<dyn Sessions>) -> Self {
        crate::tools::persisted::forget_old_results_once();
        Self {
            source,
            sessions,
            mcp: Arc::new(NetHttp),
            plugins: crate::plugins::Host::default(),
            pointers: None,
            history: None,
            boards: None,
            folders: None,
            spoken: None,
            launch: crate::tools::Launch::default(),
            live: Arc::default(),
            runtime: task::runtime().map_err(|error| error.to_string()),
            redactor: crate::tools::redactor(),
        }
    }

    pub fn with_redactor(mut self, redactor: Arc<domain::redact::Redactor>) -> Self {
        self.redactor = redactor;
        self
    }

    pub fn with_plugin_data(mut self, folder: std::path::PathBuf) -> Self {
        self.plugins = crate::plugins::Host::with_data(folder);
        self
    }

    pub fn with_pointers(mut self, pointers: Arc<dyn crate::tools::Pointers>) -> Self {
        self.pointers = Some(crate::tools::ContextPointers(pointers));
        self
    }

    pub fn with_history(mut self, history: Arc<dyn crate::history::History>) -> Self {
        self.history = Some(crate::history::HostHistory::new(history));
        self
    }
}

impl Engine {
    #[must_use]
    pub fn with_boards(mut self, boards: Arc<dyn crate::tools::kept::Boards>) -> Self {
        self.boards = Some(crate::tools::kept::HostBoards(boards));
        self
    }

    #[must_use]
    pub fn with_folders(mut self, folders: Arc<dyn crate::tools::kept::AgentFolders>) -> Self {
        self.folders = Some(crate::tools::kept::HostFolders(folders));
        self
    }
}

impl Engine {
    #[must_use]
    pub fn with_spoken(mut self, spoken: Arc<dyn crate::tools::kept::Spoken>) -> Self {
        self.spoken = Some(crate::tools::kept::HostSpoken(spoken));
        self
    }

    fn spoken_in(&self, request: &PromptRequest) -> Option<crate::tools::kept::HostSpoken> {
        let talks = request.session.command.is_none() && request.session.teammate.is_none();
        self.spoken.clone().filter(|_| talks && request.host.mail.is_some())
    }
}

impl AgentEngine for Engine {
    fn unheard(&self, session: &str) -> Vec<domain::said::Said> {
        let Some(spoken) = &self.spoken else { return Vec::new() };
        let waiting = spoken.0.waiting(session).unwrap_or_else(|error| {
            tracing::warn!(%error, "the messages a conversation did not hear could not be read");
            Vec::new()
        });
        waiting.into_iter().filter(|said| said.due.is_none()).collect()
    }

    fn models(&self) -> Vec<ModelOption> {
        Vec::new()
    }

    fn start(
        &self,
        run: RunId,
        request: &PromptRequest,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn RunHandle>, EngineError> {
        let mut workspace = Workspace::for_request(request);
        workspace.services.launch = self.launch.clone();
        workspace.services.pointers.clone_from(&self.pointers);
        workspace.services.history = self.history.as_ref().map(|history| history.read_by(request));
        workspace.services.boards.clone_from(&self.boards);
        workspace.services.folders.clone_from(&self.folders);
        workspace.services.ledger.clone_from(&request.host.ledger);
        workspace.services.desk.clone_from(&request.host.desk);
        workspace.services.spoken = self.spoken_in(request);
        workspace.services.mail = crate::tools::mail::Mailbox::of(request);
        let control = Arc::new(
            Control::new(request.policy.permission, workspace.stop.clone()).reviewed_by(request.policy.reviewer),
        );
        let resumed = request.session.resume.as_ref().filter(|_| !request.session.fork);
        if let Some((spoken, session)) = workspace.services.spoken.clone().zip(resumed) {
            control.steered().kept_by(spoken, &session.0);
        }
        let detach = Arc::clone(&workspace.detach);
        let gate = RunGate::new(run, sink);
        let job = Job {
            source: Arc::clone(&self.source),
            sessions: Arc::clone(&self.sessions),
            mcp: Arc::clone(&self.mcp),
            plugins: self.plugins.clone(),
            request: request.clone(),
            control: Arc::clone(&control),
            gate: gate.clone(),
            recorder: None,
            held: Arc::default(),
            live: live::Live::of(&self.live),
            redactor: Arc::clone(&self.redactor),
        };
        let runtime = self
            .runtime
            .as_ref()
            .map_err(|why| EngineError::Spawn { engine: "the engine", source: std::io::Error::other(why.clone()) })?;
        task::spawn(runtime, job, workspace, Arc::clone(&control), gate.clone());
        Ok(Box::new(Handle { control, gate, detach }))
    }
}

struct Handle {
    control: Arc<Control>,
    gate: RunGate,
    detach: Arc<std::sync::atomic::AtomicBool>,
}

impl RunHandle for Handle {
    fn cancel(&mut self) {
        self.control.cancel();
    }

    fn answer(&mut self, ask: &domain::AskId, decision: &Decision) {
        self.control.answer(ask, decision.clone());
    }

    fn set_mode(&mut self, mode: PermissionMode) {
        self.control.set_mode(mode);
    }

    fn steer(&mut self, text: String) {
        self.control.steer(text);
    }

    fn tell(&mut self, text: String) -> Result<(), String> {
        self.control.steered().tell(text)
    }

    fn unsteer(&mut self) {
        self.gate.emit(EngineEvent::Unsteered(self.control.steered().taken_back()));
    }

    fn background(&mut self) {
        self.detach.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}
