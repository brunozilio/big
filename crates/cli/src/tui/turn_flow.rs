use std::time::Instant;

use app::{Decision, EngineEvent, Run};
use domain::conversation::{Entry, done};

use super::app::{App, Msg};
use super::ask::Pending;
use super::stopwatch::Stopwatch;

impl App {
    pub(super) fn event(&mut self, run: domain::RunId, event: &EngineEvent) {
        if !self.turn.runs(run) {
            return;
        }
        self.before_shown(event);
        self.transcript.apply(event);
        self.after_shown(event);
        if !self.ui.focused && (matches!(event, EngineEvent::Asked(_)) || event.is_terminal()) {
            self.ui.bell = true;
        }
        if event.is_terminal() {
            self.run_ended(event);
        }
    }

    fn before_shown(&mut self, event: &EngineEvent) {
        match event {
            EngineEvent::Asked(ask) => self.asked(Pending::new(ask.clone())),
            EngineEvent::AskWithdrawn(id) | EngineEvent::Answered { ask: id, .. } => self.withdrawn(id),
            EngineEvent::Steered(text) => self.dequeue(text),
            EngineEvent::Unsteered(texts) => self.unsteered(texts),
            EngineEvent::ModeChanged(mode) => self.session.set_mode(*mode),
            EngineEvent::ContextMeasured(usage) => self.session.window = Some(usage.window),
            _ => {}
        }
    }

    fn after_shown(&mut self, event: &EngineEvent) {
        match event {
            EngineEvent::ContextMeasured(usage) => self.transcript.notice(super::context::view(usage)),
            EngineEvent::StructuredOutput(value) => {
                let shown = serde_json::to_string_pretty(value).unwrap_or_default();
                self.transcript.notice(shown);
            }
            EngineEvent::Completed { duration_ms, cost_usd } => self.count_tokens(*duration_ms, *cost_usd),
            _ => {}
        }
    }

    fn count_tokens(&mut self, duration_ms: u64, cost_usd: Option<f64>) {
        let written = self.transcript.written;
        if written == 0 {
            return;
        }
        let cost = cost_usd.filter(|cost| *cost > 0.0).map(|cost| format!(" · ${cost:.2}")).unwrap_or_default();
        let said = format!("{} · ↓ {} tokens{cost}", done(duration_ms, None), super::entries::tokens(written));
        if let Some(last @ Entry::Finished { .. }) = self.transcript.entries.last_mut() {
            *last = Entry::Notice(said);
        }
    }

    fn asked(&mut self, pending: Pending) {
        if self.ask.is_some() {
            return self.asks.push_back(pending);
        }
        self.ask = Some(pending);
        if let Some(watch) = &mut self.turn.started {
            watch.pause(Instant::now());
        }
    }

    fn withdrawn(&mut self, id: &app::AskId) {
        self.asks.retain(|pending| pending.ask.id != *id);
        if self.ask.as_ref().is_some_and(|pending| pending.ask.id == *id) {
            self.ask_closed();
        }
    }

    fn ask_closed(&mut self) {
        self.ask = self.asks.pop_front();
        if let (None, Some(watch)) = (&self.ask, &mut self.turn.started) {
            watch.resume(Instant::now());
        }
    }

    fn unsteered(&mut self, texts: &[String]) {
        for text in texts {
            self.dequeue(text);
        }
        if !texts.is_empty() {
            self.prompt.put_back(texts.join("\n\n"));
        }
    }

    fn run_ended(&mut self, event: &EngineEvent) {
        self.turn.run = None;
        self.turn.started = None;
        self.ask = None;
        self.asks.clear();
        if matches!(event, EngineEvent::Cancelled) {
            self.unqueue();
        } else if !self.turn.queued.is_empty() {
            let next = self.turn.queued.remove(0);
            self.send(next);
        }
    }

    pub(super) fn send(&mut self, text: String) {
        let Some(session) = self.session.live() else {
            self.prompt.put_back(text);
            let why = if self.catalog.loading { "The models are still loading." } else { "No model yet: /model." };
            return self.transcript.error(why);
        };
        let prompt = self.prompt.pastes.unfold(&text);
        let started = session.send_with_images(&prompt, self.prompt.attachments.named_in(&text));
        self.transcript.clear_passing();
        self.transcript.push(Entry::User(text));
        self.follow(started);
    }

    pub(super) fn steer(&mut self, text: &str) {
        let text = self.prompt.pastes.unfold(text);
        if let Some(run) = &self.turn.run
            && let Err(error) = run.steer(&text)
        {
            self.transcript.error(error.to_string());
        }
        self.turn.queued.push(text);
    }

    fn dequeue(&mut self, text: &str) {
        if let Some(at) = self.turn.queued.iter().position(|queued| queued == text) {
            self.turn.queued.remove(at);
        }
    }

    fn unqueue(&mut self) {
        if !self.turn.queued.is_empty() {
            let text = std::mem::take(&mut self.turn.queued).join("\n\n");
            self.prompt.put_back(text);
        }
    }

    pub(super) fn follow(&mut self, started: Result<Run, app::Error>) {
        let run = match started {
            Ok(run) => run,
            Err(error) => return self.transcript.error(error.to_string()),
        };
        self.turn.run = Some(run.control());
        self.turn.started = Some(Stopwatch::start(Instant::now()));
        self.transcript.begin();
        self.ui.scroll = 0;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let id = run.id();
            for event in run {
                if tx.send(Msg::Event(id, Box::new(event))).is_err() {
                    break;
                }
            }
        });
    }

    pub fn cancel(&mut self) {
        if let Some(run) = &self.turn.run
            && let Err(error) = run.cancel()
        {
            self.transcript.error(error.to_string());
        }
    }

    pub fn answer(&mut self, decision: Decision) {
        let pending = self.ask.take();
        self.ask_closed();
        if let (Some(pending), Some(run)) = (pending, &self.turn.run)
            && let Err(error) = run.answer(pending.ask.id, decision)
        {
            self.transcript.error(error.to_string());
        }
    }
}
