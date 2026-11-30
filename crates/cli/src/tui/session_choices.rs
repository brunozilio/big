use app::{Effort, Model, PermissionMode};
use domain::MainAgentSpec;
use domain::command::mode_label;

use super::agents::MAIN;
use super::app::App;
use super::picker::{Picker, PickerKind};

const NEXT: &str = ", from the next message";

fn mode_about(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Auto => "Works on its own; risky actions are still checked",
        PermissionMode::Ask => "Ask before edits and commands",
        PermissionMode::Plan => "Read and plan only",
    }
}

fn effort_about(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "Quickest answers, least reasoning",
        Effort::Medium => "Balanced",
        Effort::High => "More reasoning for harder work",
        Effort::XHigh => "Extended reasoning",
        Effort::Max => "As much reasoning as the model allows",
    }
}

impl App {
    fn chosen(&mut self, text: &str) {
        let when = if self.busy() { NEXT } else { "" };
        self.transcript.replace_passing(format!("{text}{when}."));
    }

    pub(super) fn next_mode(&mut self) {
        self.session.set_mode(self.mode().next());
        if self.busy() {
            self.chosen(&format!("Mode: {}", mode_label(self.mode())));
        }
    }

    pub(super) fn mode_picker(&mut self) {
        let modes = PermissionMode::ALL;
        let cursor = modes.iter().position(|mode| *mode == self.mode()).unwrap_or(0);
        let items = modes.iter().map(|mode| (mode_label(*mode).to_owned(), mode_about(*mode).to_owned())).collect();
        self.overlays.picker = Some(Picker::new(PickerKind::Mode, "Permission mode", items, cursor));
    }

    pub(super) fn switch_mode(&mut self, mode: PermissionMode) {
        self.session.set_mode(mode);
        self.chosen(&format!("Mode: {}", mode_label(mode)));
    }

    pub(super) fn model_picker(&mut self) {
        if self.catalog.models.is_empty() && !self.catalog.loading {
            self.load_models();
        }
        self.overlays.picker = Some(self.models_listed());
    }

    pub(super) fn models_listed(&self) -> Picker {
        let models = &self.catalog.models;
        let current = self.model().map(|model| model.id.as_str());
        let items = models.iter().map(|model| (model.label.clone(), model.id.clone())).collect();
        let cursor = models.iter().position(|model| Some(model.id.as_str()) == current).unwrap_or(0);
        Picker::new(PickerKind::Model, "Model", items, cursor)
    }

    pub(super) fn set_model_named(&mut self, wanted: &str) {
        match self.catalog.models.iter().find(|model| model.is_named(wanted)).cloned() {
            Some(model) => self.set_model(model),
            None => self.transcript.error(format!("No model named {wanted}. /model lists them.")),
        }
    }

    pub fn set_model(&mut self, model: Model) {
        self.chosen(&format!("Model: {}", model.label));
        if !self.session.set_model(model.clone()) {
            return self.start_session(model);
        }
        super::warming::begin(self);
    }

    pub(super) fn effort_picker(&mut self) {
        let efforts = self.session.efforts();
        if efforts.is_empty() {
            return self.without_efforts();
        }
        let items = efforts.iter().map(|e| (e.cli_value().to_owned(), effort_about(*e).to_owned())).collect();
        let cursor = efforts.iter().position(|effort| *effort == self.session.effort()).unwrap_or(0);
        self.overlays.picker = Some(Picker::new(PickerKind::Effort, "Effort", items, cursor));
    }

    pub(super) fn set_effort(&mut self, effort: Effort) {
        let efforts = self.session.efforts();
        if efforts.is_empty() {
            return self.without_efforts();
        }
        if !efforts.contains(&effort) {
            let offered: Vec<&str> = efforts.iter().map(|effort| effort.cli_value()).collect();
            return self.transcript.error(format!("This model takes these efforts: {}.", offered.join(", ")));
        }
        self.session.set_effort(effort);
        self.chosen(&format!("Effort: {}", effort.cli_value()));
    }

    fn without_efforts(&mut self) {
        self.transcript.notice(match self.model() {
            Some(model) => format!("{} has no effort levels to choose.", model.label),
            None => "Choose a model first: /model.".to_owned(),
        });
    }

    pub(super) fn take_agent(&mut self, agent: Option<MainAgentSpec>) {
        let name = agent.as_ref().map_or(MAIN, |agent| agent.name.as_str()).to_owned();
        self.session.set_agent(agent);
        self.chosen(&format!("Agent: {name}"));
    }
}
