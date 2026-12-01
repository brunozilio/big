use app::Model;
use domain::conversation::Transcript;

use super::app::App;
use super::picker::PickerKind;
use super::turn::Turn;

const NO_PROVIDER: &str = "No provider is connected; connect one in the app, then /model.";

impl App {
    pub(super) fn ready(&mut self, models: Result<Vec<Model>, String>) {
        self.catalog.loading = false;
        match models {
            Ok(models) => self.catalog.models = models,
            Err(error) => return self.transcript.error(format!("Could not list the models: {error}")),
        }
        if self.overlays.picker.as_ref().is_some_and(|picker| picker.kind == PickerKind::Model) {
            let query = self.overlays.picker.take().map(|picker| picker.query).unwrap_or_default();
            let mut listed = self.models_listed();
            if !query.is_empty() {
                listed.narrow(&query);
            }
            self.overlays.picker = Some(listed);
        }
        if !self.session.is_some() {
            self.start_wanted();
        }
        if self.session.is_some()
            && let Some(id) = self.session.resume.take()
        {
            super::resuming::begin(self, &id);
        }
    }

    fn start_wanted(&mut self) {
        let Some(wanted) = self.session.wanted.take() else {
            return match self.catalog.models.first().cloned() {
                Some(model) => self.start_session(model),
                None => self.transcript.error(NO_PROVIDER),
            };
        };
        match self.catalog.models.iter().find(|model| model.is_named(&wanted)).cloned() {
            Some(model) => self.start_session(model),
            None => {
                self.transcript.error(format!("No connected provider serves {wanted}."));
                self.model_picker();
            }
        }
    }

    pub(super) fn start_session(&mut self, model: Model) {
        let session = self.client.session(self.cwd.clone(), model);
        self.session.adopt(session);
        super::warming::begin(self);
    }

    pub(super) fn new_session(&mut self) {
        if let Some(run) = self.turn.run.take() {
            let _ = run.cancel();
        }
        if let Some(model) = self.model().cloned() {
            self.start_session(model);
        }
        self.session.window = None;
        self.transcript = Transcript::default();
        self.prompt.forget_the_conversation();
        self.turn = Turn::default();
        self.ask = None;
        self.asks.clear();
        self.ui.scroll = 0;
    }

    pub(super) fn compact(&mut self, focus: &str) {
        if self.busy() {
            return self.transcript.notice("Wait for the agent to finish before compacting.");
        }
        let Some(session) = self.session.live() else { return };
        let started = session.compact_on(focus);
        if started.is_ok() {
            self.transcript.notice("Compacting the conversation…");
        }
        self.follow(started);
    }
}
