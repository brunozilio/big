use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use app::{Link, Model, PermissionMode};
use crossbeam_channel::{Receiver, Sender};

use super::Start;
use super::ask::Pending;
use super::background::Watch;
use super::catalog::Catalog;
use super::overlays::Overlays;
use super::prompt_state::PromptState;
use super::session_state::SessionState;
use super::turn::Turn;
use super::ui_state::Ui;
use super::workers::Workers;
use domain::conversation::Transcript;

pub use super::msg::Msg;

const ENDS_WITHIN: Duration = Duration::from_secs(2);

pub struct App {
    pub client: Link,
    pub cwd: PathBuf,
    pub session: SessionState,
    pub transcript: Transcript,
    pub prompt: PromptState,
    pub turn: Turn,
    pub ask: Option<Pending>,
    pub asks: VecDeque<Pending>,
    pub ui: Ui,
    pub overlays: Overlays,
    pub catalog: Catalog,
    pub background: Watch,
    pub warming: Option<super::warming::Warming>,
    pub(super) tx: Sender<Msg>,
    workers: Workers,
    pub rx: Receiver<Msg>,
}

impl App {
    pub fn new(client: Link, start: Start) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut app = Self {
            client,
            cwd: start.cwd,
            session: SessionState::new(start.model, start.mode, start.agent),
            transcript: Transcript::default(),
            prompt: PromptState::default(),
            turn: Turn::default(),
            ask: None,
            asks: VecDeque::new(),
            ui: Ui::default(),
            overlays: Overlays::default(),
            catalog: Catalog { agents: start.agents, ..Catalog::default() },
            background: Watch::default(),
            warming: None,
            workers: Workers::default(),
            tx,
            rx,
        };
        app.session.resume = start.resume;
        app.load_models();
        let cwd = app.cwd.clone();
        app.spawn(move |client| Msg::Skills(client.skills(&cwd).map_err(|error| error.to_string())));
        app
    }

    pub(super) fn load_models(&mut self) {
        self.catalog.loading = true;
        self.spawn(|client| Msg::Models(client.models().map_err(|error| error.to_string())));
    }

    pub fn busy(&self) -> bool {
        self.turn.busy()
    }

    pub fn mode(&self) -> PermissionMode {
        self.session.mode()
    }

    pub fn model(&self) -> Option<&Model> {
        self.session.model()
    }

    pub fn interrupt(&mut self) {
        if self.busy() {
            self.cancel();
        } else if self.overlays.any() {
            self.overlays.close();
        } else if !self.prompt.input.is_empty() {
            self.prompt.input.clear();
        } else {
            self.ui.quit = true;
        }
    }

    pub(super) fn spawn(&self, work: impl FnOnce(&Link) -> Msg + Send + 'static) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.workers.run(move || {
            let _ = tx.send(work(&client));
        });
    }

    pub(super) fn leave(&mut self) {
        self.cancel();
        let deadline = Instant::now() + ENDS_WITHIN;
        while self.busy() {
            let Ok(msg) = self.rx.recv_deadline(deadline) else { return };
            self.turn.queued.clear();
            self.message(msg);
        }
    }
}
