use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app::{Client, EngineEvent, Headless, PermissionMode, RunControl, SessionId};
use domain::conversation::Entry;
use serde_json::Value;

use crate::error::{ApiError, ApiResult, said};
use crate::marks::now_ms;
use crate::session_view::{self, Shown};

const IDLE: Duration = Duration::from_secs(1800);
const NOTIFY_GAP: Duration = Duration::from_millis(300);

pub type Notify = Arc<dyn Fn(&str) + Send + Sync>;

struct Going {
    control: RunControl,
    shown: Shown,
}

struct Held {
    client: Client,
    used: Instant,
}

#[derive(Clone, Default)]
pub struct Chats {
    held: Arc<Mutex<HashMap<String, Held>>>,
    runs: Arc<Mutex<HashMap<String, Going>>>,
    suggestions: Arc<Mutex<HashMap<String, String>>>,
}

struct Resumed {
    client: Client,
    folder: PathBuf,
    model: app::Model,
    agent: Option<domain::MainAgentSpec>,
    session: String,
    mode: Option<PermissionMode>,
    style: Option<String>,
    language: Option<domain::Language>,
    owner: Option<String>,
    reach: Vec<String>,
    circle: Vec<String>,
    more: Vec<PathBuf>,
    read: Vec<PathBuf>,
    told: Option<String>,
}

impl Resumed {
    fn session(&self) -> app::Session {
        let id = SessionId(self.session.clone());
        let mut session =
            self.client.session(self.folder.clone(), self.model.clone()).resume(id).agent(self.agent.clone());
        if let Some(mode) = self.mode {
            session.set_permission(mode);
        }
        session.set_headless(Headless {
            output_style: self.style.clone(),
            language: self.language,
            owner: self.owner.clone(),
            reach: self.reach.clone(),
            circle: self.circle.clone(),
            add_dirs: self.more.clone(),
            read_dirs: self.read.clone(),
            append_system: self.told.clone(),
            ..Headless::default()
        });
        session
    }
}

struct Started<'a> {
    run: app::Run,
    early: Vec<EngineEvent>,
    text: &'a str,
    from: Option<String>,
    shown: Shown,
    stay: Option<orchestrator::places::Stay>,
}

impl std::fmt::Debug for Chats {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Chats").finish_non_exhaustive()
    }
}

pub type Offer = Arc<dyn Fn(u64) + Send + Sync>;

pub struct Message<'a> {
    pub session: &'a str,
    pub folder: PathBuf,
    pub text: &'a str,
    pub marked: Option<&'a str>,
    pub model: app::Model,
    pub effort: Option<app::Effort>,
    pub agent: Option<domain::MainAgentSpec>,
    pub mode: Option<PermissionMode>,
    pub style: Option<String>,
    pub language: Option<domain::Language>,
    pub shown: Shown,
    pub owner: Option<String>,
    pub reach: Vec<String>,
    pub circle: Vec<String>,
    pub more: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    pub from: Option<String>,
    pub stay: Option<orchestrator::places::Stay>,
    pub told: Option<String>,
    pub offer: Option<Offer>,
}

impl Chats {
    fn locked(&self) -> MutexGuard<'_, HashMap<String, Going>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn all_held(&self) -> MutexGuard<'_, HashMap<String, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn client(&self, session: &str) -> Option<Client> {
        self.all_held().get(session).map(|held| held.client.clone())
    }

    pub fn forget(&self, session: &str) {
        let held = self.all_held().remove(session);
        drop(held);
    }

    fn client_for(&self, base: &Client, message: &Message<'_>) -> ApiResult<Client> {
        let mut all = self.all_held();
        let client = match all.get(message.session) {
            Some(held) => held.client.clone(),
            None => base.sibling().map_err(ApiError::failed)?,
        };
        if let Some(offer) = &message.offer {
            offer(client.id());
        }
        let held = Held { client: client.clone(), used: Instant::now() };
        all.insert(message.session.to_owned(), held);
        Ok(client)
    }

    pub fn release_idle(&self) {
        let running: Vec<String> = self.locked().keys().cloned().collect();
        let mut released = Vec::new();
        self.all_held().retain(|session, held| {
            let kept = running.contains(session) || held.used.elapsed() < IDLE || !held.client.resting();
            if !kept {
                released.push(held.client.clone());
            }
            kept
        });
        drop(released);
    }

    pub fn release_rested(&self) {
        let running: Vec<String> = self.locked().keys().cloned().collect();
        let mut all = self.all_held();
        let rested: Vec<Held> =
            all.extract_if(|session, _| !running.contains(session)).map(|(_, held)| held).collect();
        drop(all);
        drop(rested);
    }

    pub fn running(&self, session: &str) -> bool {
        self.locked().contains_key(session)
    }

    pub fn count(&self) -> usize {
        self.locked().len()
    }

    pub fn background(&self) -> usize {
        let running: Vec<String> = self.locked().keys().cloned().collect();
        let held = self.all_held();
        let clients: Vec<Client> =
            held.iter().filter(|(session, _)| !running.contains(session)).map(|(_, held)| held.client.clone()).collect();
        drop(held);
        clients.iter().filter(|client| client.working()).count()
    }

    pub fn stop_all(&self) {
        for (session, going) in self.locked().iter() {
            if let Err(error) = going.control.cancel() {
                tracing::warn!(%error, session, "a run could not be stopped");
            }
        }
    }

    pub fn view(&self, session: &str) -> Option<(Vec<Value>, &'static str, String, String)> {
        let runs = self.locked();
        let going = runs.get(session)?;
        let pending = going.shown.transcript.ask().map(|pending| &pending.ask);
        let events = session_view::events(&going.shown, pending.map(std::slice::from_ref).unwrap_or_default());
        let status = session_view::status(&going.shown.transcript, pending.is_some());
        Some((events, status, going.shown.mode.clone(), going.shown.model.clone()))
    }

    pub fn suggestion(&self, session: &str) -> Option<String> {
        self.suggestions.lock().unwrap_or_else(PoisonError::into_inner).get(session).cloned()
    }

    pub fn side(client: &Client, message: &Message<'_>) -> ApiResult<String> {
        let resumed = Resumed {
            client: client.clone(),
            folder: message.folder.clone(),
            model: message.model.clone(),
            agent: message.agent.clone(),
            session: message.session.to_owned(),
            mode: message.mode,
            style: message.style.clone(),
            language: message.language,
            owner: message.owner.clone(),
            reach: message.reach.clone(),
            circle: message.circle.clone(),
            more: message.more.clone(),
            read: message.read.clone(),
            told: message.told.clone(),
        };
        resumed.session().side(message.text).and_then(app::Run::side_answer).map_err(ApiError::failed)
    }

    pub fn pending(&self, session: &str) -> Option<domain::AgentAsk> {
        self.locked().get(session).and_then(|going| going.shown.transcript.ask().map(|pending| pending.ask.clone()))
    }

    pub fn send(&self, client: &Client, message: Message<'_>, notify: Notify) -> ApiResult<()> {
        if self.running(message.session) {
            return Err(ApiError::busy(said(
                "This conversation is still answering.",
                "Esta conversación todavía está respondiendo.",
                "Esta conversa ainda está respondendo.",
            )));
        }
        self.suggestions.lock().unwrap_or_else(PoisonError::into_inner).remove(message.session);
        let resumed = Resumed {
            client: self.client_for(client, &message)?,
            folder: message.folder.clone(),
            model: message.model.clone(),
            agent: message.agent.clone(),
            session: message.session.to_owned(),
            mode: message.mode,
            style: message.style.clone(),
            language: message.language,
            owner: message.owner.clone(),
            reach: message.reach.clone(),
            circle: message.circle.clone(),
            more: message.more.clone(),
            read: message.read.clone(),
            told: message.told.clone(),
        };
        let mut session = resumed.session();
        if let Some(effort) = message.effort {
            session = session.effort(effort);
        }
        let from = message.from.as_deref();
        let run = match message.marked {
            Some(marked) => session.send_told(message.text, marked, from),
            None => session.send_from(message.text, from),
        };
        let run = run.map_err(ApiError::failed)?;
        let started = Started { run, early: Vec::new(), text: message.text, from: message.from, shown: message.shown, stay: message.stay };
        self.track(started, resumed, notify)
    }

    fn track(&self, started: Started<'_>, resumed: Resumed, notify: Notify) -> ApiResult<()> {
        let Started { run, early, text, from, mut shown, stay } = started;
        let session = resumed.session.clone();
        shown.model = resumed.model.id.clone();
        let text = text.to_owned();
        shown.transcript.close_unfinished();
        if !text.is_empty() {
            shown.transcript.push(match from {
                Some(from) => Entry::Sent { from, text },
                None => Entry::User(text),
            });
        }
        shown.transcript.begin();
        for event in &early {
            shown.transcript.apply(event);
        }
        shown.stamp(now_ms());
        self.locked().insert(session.clone(), Going { control: run.control(), shown });
        notify(&session);
        let chats = self.clone();
        let pumped =
            std::thread::Builder::new().name("web-chat".into()).spawn(move || chats.pump(run, &resumed, &notify, stay));
        if let Err(error) = pumped {
            self.locked().remove(&session);
            return Err(ApiError::failed(error));
        }
        Ok(())
    }

    fn pump(
        &self,
        run: app::Run,
        resumed: &Resumed,
        notify: &Notify,
        stay: Option<orchestrator::places::Stay>,
    ) {
        let session = resumed.session.as_str();
        let mut told = Instant::now();
        let mut completed = false;
        for event in run {
            completed |= matches!(event, EngineEvent::Completed { .. });
            let streaming = matches!(event, EngineEvent::TextDelta(_) | EngineEvent::ThinkingDelta(_));
            if let Some(going) = self.locked().get_mut(session) {
                going.shown.transcript.apply(&event);
                going.shown.stamp(now_ms());
            }
            if !streaming || told.elapsed() >= NOTIFY_GAP {
                notify(session);
                told = Instant::now();
            }
        }
        if let Some(held) = self.all_held().get_mut(session) {
            held.used = Instant::now();
        }
        if let Some(stay) = stay.as_ref().filter(|_| completed) {
            stay.heard();
        }
        drop(stay);
        self.locked().remove(session);
        notify(session);
        if completed {
            self.suggest(resumed, notify);
        }
    }

    fn suggest(&self, resumed: &Resumed, notify: &Notify) {
        let answer = resumed.session().suggest().and_then(app::Run::chore_answer);
        let Ok(Some(domain::ChoreAnswer::Suggestion(text))) = answer else { return };
        if self.running(&resumed.session) {
            return;
        }
        self.suggestions.lock().unwrap_or_else(PoisonError::into_inner).insert(resumed.session.clone(), text);
        notify(&resumed.session);
    }

    pub fn answer(&self, session: &str, ask: &str, decision: domain::Decision) -> ApiResult<()> {
        let runs = self.locked();
        let going = runs.get(session).ok_or_else(|| {
            ApiError::missing(said(
                "Nothing in this conversation is waiting for an answer.",
                "Nada en esta conversación espera respuesta.",
                "Nada nesta conversa espera resposta.",
            ))
        })?;
        going.control.answer(app::AskId(ask.to_owned()), decision).map_err(ApiError::failed)
    }

    pub fn steer(&self, session: &str, text: &str) -> ApiResult<bool> {
        let control = self.locked().get(session).map(|going| going.control.clone());
        match control {
            Some(control) => control.tell(text).map(|()| true).map_err(ApiError::failed),
            None => Ok(false),
        }
    }

    pub fn stop(&self, session: &str) -> ApiResult<bool> {
        let runs = self.locked();
        match runs.get(session) {
            Some(going) => going.control.cancel().map(|()| true).map_err(ApiError::failed),
            None => Ok(false),
        }
    }
}
