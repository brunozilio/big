use std::sync::Arc;

use domain::{EngineEvent, EngineProblem, SessionCommand, SessionId};
use platform::sync::Locked;

use crate::engine::MAX_OUTPUT;
use crate::engine::job::Job;
use crate::engine::stop::Stop;
use crate::meter::{Ledger, Metered};
use crate::model::TurnRequest;
use crate::transcript::Message;

pub(in crate::engine) struct LoadedSession {
    pub(in crate::engine) id: SessionId,
    pub(in crate::engine) history: Vec<Message>,
}

impl Job {
    pub(in crate::engine) fn load_session(&mut self) -> Result<LoadedSession, Stop> {
        let command = self.request.session.command;
        if command.is_some_and(|c| !c.stands_alone()) && self.request.session.resume.is_none() {
            return Err(Stop::failed("There is no conversation to work on yet."));
        }
        self.hold_the_answered_session()?;
        let stored = self.stored_or_new()?;
        let forked = self.request.session.fork && command.is_none();
        let session = if forked { LoadedSession { id: new_id(), ..stored } } else { stored };
        if command.is_none() && (forked || self.request.session.resume.is_none()) {
            self.hold_the_new_session(&session.id)?;
        }
        match command {
            Some(chore) if chore.is_chore() => Err(self.chore(chore, &session.history)),
            Some(SessionCommand::Rewind(index)) => Err(self.rewind(session, index)),
            Some(SessionCommand::Branch(index)) => Err(self.branch(&session, index)),
            _ => {
                self.open_session(&session.id);
                Ok(session)
            }
        }
    }

    fn hold_the_answered_session(&mut self) -> Result<(), Stop> {
        let answering = self
            .request
            .session
            .resume
            .as_ref()
            .filter(|_| !self.request.session.command.is_some_and(|c| c.is_chore()));
        let held =
            answering.map(|id| self.sessions.hold(&self.request.session.cwd, id)).transpose().map_err(Stop::failed)?;
        self.hold(held);
        Ok(())
    }

    fn hold_the_new_session(&mut self, id: &SessionId) -> Result<(), Stop> {
        let new = self.sessions.hold_new(&self.request.session.cwd, id).map_err(Stop::failed)?;
        if new.held() {
            let before = self.held.locked().take();
            self.hold(Some(crate::sessions::Hold::until_dropped((before, new))));
        }
        Ok(())
    }

    fn stored_or_new(&self) -> Result<LoadedSession, Stop> {
        let Some(id) = &self.request.session.resume else {
            return Ok(LoadedSession { id: new_id(), history: Vec::new() });
        };
        let loaded = self.sessions.load_for_checked(&self.request.session.cwd, id);
        for notice in self.sessions.take_notices() {
            self.gate.emit(EngineEvent::Notice(notice));
        }
        let history = match loaded {
            Ok(Some(history)) => {
                let mut history = crate::sessions::repaired(history);
                crate::materials::bring_back(objects::installed().as_ref(), &id.0, &mut history);
                crate::upkeep::forget_lost_transcripts(&mut history);
                history
            }
            Err(error) => return Err(Stop::failed(format!("Could not restore the conversation: {error}"))),
            Ok(None) if self.request.session.command.is_some_and(SessionCommand::is_chore) => Vec::new(),
            Ok(None) => {
                return Err(Stop::Diagnosed {
                    problem: EngineProblem::SessionNotFound,
                    message: "The conversation to continue was not found.".into(),
                });
            }
        };
        Ok(LoadedSession { id: id.clone(), history })
    }

    fn chore(&self, command: SessionCommand, history: &[Message]) -> Stop {
        let api = match self.source.api(&self.request) {
            Ok(api) => api,
            Err(error) => return Stop::Model(error),
        };
        let ledger = Arc::new(Ledger::default());
        let metered = self.metered(api, &ledger, self.request.session.model.clone());
        let attribution = metered.attribution.as_origin(command.origin());
        let api = Metered { calls: None, budgets: Vec::new(), attribution, ..metered };
        let emit = |event: EngineEvent| {
            self.gate.emit(event);
        };
        let api = crate::engine::small_model::OrSession {
            api: &api,
            session: self.request.session.model.id.clone(),
            provider: self.request.session.model.provider,
            requires: self.requires(),
            emit: &emit,
        };
        let answering = command == SessionCommand::Answer;
        let small = if answering { None } else { self.chore_model(command) };
        let template = TurnRequest {
            model: small.unwrap_or_else(|| self.request.session.model.id.clone()),
            system: crate::prompt::text("chores"),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: if answering { self.request.session.effort } else { domain::Effort::Low },
            max_tokens: MAX_OUTPUT,
            intent: crate::model::Intent::ONCE,
        };
        let stop = self.control.stop_flag();
        let gate = self.gate.clone();
        let mut said = move |piece: String| {
            gate.emit(EngineEvent::TextDelta(piece));
        };
        match crate::chores::answer(command, &api, &template, &self.request.prompt, history, stop, &mut said) {
            Ok(Some(answer)) => {
                self.gate.emit(EngineEvent::Chore(answer));
            }
            Ok(None) => {}
            Err(error) => return Stop::Model(error),
        }
        Stop::completed(ledger.cost())
    }

    fn chore_model(&self, command: SessionCommand) -> Option<String> {
        let roles = crate::engine::roles::of_chore(&crate::tiers::current(), &self.request);
        self.small_model(&roles, command.feature(), &self.source.catalog(&self.request))
    }
}

fn new_id() -> SessionId {
    SessionId(uuid::Uuid::new_v4().to_string())
}
