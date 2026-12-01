use app::{EngineEvent, Model};

use super::resuming::{Conversation, Resumed};

pub enum Msg {
    Models(Result<Vec<Model>, String>),
    Skills(Result<Vec<(String, String)>, String>),
    Event(domain::RunId, Box<EngineEvent>),
    Clipboard(Result<Option<domain::Image>, String>),
    Conversations(Result<Vec<Conversation>, String>),
    Resumed(Box<Resumed>),
    Background(Option<Vec<String>>),
    Warmed(String),
    Error(String),
    Nothing,
}

impl super::app::App {
    pub fn message(&mut self, msg: Msg) {
        match msg {
            Msg::Models(models) => self.ready(models),
            Msg::Skills(Ok(skills)) => self.catalog.skills = Some(skills),
            Msg::Skills(Err(error)) => {
                self.catalog.skills = Some(Vec::new());
                self.transcript.error(format!("Could not read the skills of this folder: {error}"));
            }
            Msg::Event(run, event) => self.event(run, &event),
            Msg::Clipboard(found) => super::attach::clipboard_read(self, found),
            Msg::Conversations(found) => super::resuming::listed(self, found),
            Msg::Resumed(resumed) => super::resuming::arrived(self, *resumed),
            Msg::Background(running) => super::background::arrived(self, running),
            Msg::Warmed(model) => super::warming::ended(self, &model),
            Msg::Error(text) => self.transcript.error(text),
            Msg::Nothing => {}
        }
    }
}
