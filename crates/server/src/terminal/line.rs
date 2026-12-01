use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app::{Backend as _, ClientCommand, EngineEvent, Envelope, LocalBackend, Reply, RequestId, ServerEvent};
use crossbeam_channel::{Receiver, Sender};
use domain::RunId;
use serde_json::Value;
use tokio::sync::watch;

use super::computer::Lent;
use crate::error::ApiResult;

const KEPT_EVENTS: usize = 20_000;
const TICK: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(60);
const WORKING_ALONE: Duration = Duration::from_secs(1800);

pub type Seen = Box<dyn Fn(&Arc<Line>, &str, &EngineEvent) + Send>;

#[derive(Debug)]
struct Kept {
    events: VecDeque<(u64, String)>,
    last: u64,
    running: HashSet<RunId>,
    sessions: HashMap<RunId, String>,
    asked: HashMap<RunId, String>,
    openings: HashMap<String, String>,
    calls: HashMap<u64, Sender<Value>>,
    next_call: u64,
    streams: usize,
    alone_since: Instant,
}

#[derive(Debug)]
pub struct Line {
    pub owner: String,
    pub application: Option<String>,
    pub lent: Option<Lent>,
    pub folder: PathBuf,
    pub more: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    commands: Mutex<Option<Sender<Envelope<ClientCommand>>>>,
    kept: Mutex<Kept>,
    told: watch::Sender<u64>,
    stays: Mutex<Vec<(PathBuf, orchestrator::places::Stay)>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Told {
    Events(Vec<(u64, String)>),
    Lost,
    Ended,
}

pub struct Stream {
    line: Arc<Line>,
    changed: watch::Receiver<u64>,
    after: u64,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Stream").field("after", &self.after).finish_non_exhaustive()
    }
}

impl Line {
    pub fn open(
        asker: (String, Option<String>, Option<Lent>),
        places: (PathBuf, Vec<PathBuf>, Vec<PathBuf>),
        backend: (LocalBackend, Receiver<()>),
        seen: Seen,
        ended: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<Arc<Line>> {
        let (commands, asked) = crossbeam_channel::unbounded();
        let (folder, more, read) = places;
        let (owner, application, lent) = asker;
        let line = Arc::new(Line {
            owner,
            application,
            lent,
            folder,
            more,
            read,
            commands: Mutex::new(Some(commands)),
            kept: Mutex::new(Kept {
                events: VecDeque::new(),
                last: 0,
                running: HashSet::new(),
                sessions: HashMap::new(),
                asked: HashMap::new(),
                openings: HashMap::new(),
                calls: HashMap::new(),
                next_call: 0,
                streams: 0,
                alone_since: Instant::now(),
            }),
            told: watch::channel(0).0,
            stays: Mutex::default(),
        });
        let pumped = Arc::clone(&line);
        std::thread::Builder::new().name("terminal-line".into()).spawn(move || {
            let pumping = std::panic::AssertUnwindSafe(|| pumped.pump(backend, &asked, &seen));
            if std::panic::catch_unwind(pumping).is_err() {
                tracing::error!("a terminal's connection broke");
            }
            pumped.close();
            pumped.leave();
            ended();
        })?;
        Ok(line)
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stay(
        &self,
        folder: &std::path::Path,
        staying: impl FnOnce() -> ApiResult<Option<orchestrator::places::Stay>>,
    ) -> ApiResult<()> {
        let mut stays = self.stays.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.closed() && stays.iter().all(|(known, _)| known != folder)
            && let Some(stay) = staying()?
        {
            stays.push((folder.to_path_buf(), stay));
        }
        Ok(())
    }

    pub fn moved(&self, data: &std::path::Path) -> Option<String> {
        let stays = self.stays.lock().unwrap_or_else(PoisonError::into_inner);
        let told: Vec<String> = stays.iter().filter_map(|(_, stay)| stay.told(data)).collect();
        (!told.is_empty()).then(|| told.join("\n\n"))
    }

    fn leave(&self) {
        let stays = std::mem::take(&mut *self.stays.lock().unwrap_or_else(PoisonError::into_inner));
        stays.iter().for_each(|(_, stay)| stay.heard());
        drop(stays);
    }

    pub fn send(&self, command: Envelope<ClientCommand>) -> bool {
        let commands = self.commands.lock().unwrap_or_else(PoisonError::into_inner);
        commands.as_ref().is_some_and(|commands| commands.send(command).is_ok())
    }

    pub fn close(&self) {
        self.commands.lock().unwrap_or_else(PoisonError::into_inner).take();
        self.kept().calls.clear();
        self.told.send_modify(|told| *told += 1);
    }

    pub fn closed(&self) -> bool {
        self.commands.lock().unwrap_or_else(PoisonError::into_inner).is_none()
    }

    fn abandoned(&self) -> bool {
        let kept = self.kept();
        let patience = if kept.running.is_empty() { IDLE } else { WORKING_ALONE };
        kept.streams == 0 && kept.alone_since.elapsed() > patience
    }

    fn pump(
        self: &Arc<Self>,
        backend: (LocalBackend, Receiver<()>),
        asked: &Receiver<Envelope<ClientCommand>>,
        seen: &Seen,
    ) {
        let (backend, woken) = backend;
        while backend.alive() && !self.abandoned() {
            crossbeam_channel::select! {
                recv(woken) -> woken => if woken.is_err() { return },
                recv(asked) -> command => match command {
                    Ok(command) => if backend.send(command).is_err() { return },
                    Err(_) => return,
                },
                default(TICK) => {}
            }
            while let Some(event) = backend.try_recv() {
                self.keep(&event, seen);
            }
        }
    }

    pub fn asked(&self, run: RunId, text: &str) {
        self.kept().asked.insert(run, text.to_owned());
    }

    pub fn call(&self, tool: &str, input: &Value) -> (u64, Receiver<Value>) {
        let (answer, answered) = crossbeam_channel::bounded(1);
        let call = {
            let mut kept = self.kept();
            kept.next_call += 1;
            let call = kept.next_call;
            if !self.closed() {
                kept.calls.insert(call, answer);
            }
            call
        };
        self.tell(&ServerEvent::Call { call, tool: tool.to_owned(), input: input.clone() });
        (call, answered)
    }

    pub fn answered(&self, call: u64, answer: Value) -> bool {
        let waiting = self.kept().calls.remove(&call);
        waiting.is_some_and(|waiting| waiting.send(answer).is_ok())
    }

    pub fn give_up(&self, call: u64) {
        if self.kept().calls.remove(&call).is_some() {
            self.tell(&ServerEvent::CallStopped { call });
        }
    }

    pub fn away_for(&self) -> Duration {
        let kept = self.kept();
        if kept.streams > 0 { Duration::ZERO } else { kept.alone_since.elapsed() }
    }

    fn tell(&self, event: &ServerEvent) {
        self.record(event);
        self.told.send_modify(|told| *told += 1);
    }

    pub fn opening(&self, session: &str) -> String {
        self.kept().openings.get(session).cloned().unwrap_or_default()
    }

    pub fn answer(&self, id: RequestId, reply: Reply) {
        self.tell(&ServerEvent::Reply { id, reply });
    }

    fn keep(self: &Arc<Self>, event: &ServerEvent, seen: &Seen) {
        let session = self.record(event);
        if let (Some(session), ServerEvent::Run { event, .. }) = (session, event) {
            seen(self, &session, event);
        }
        self.told.send_modify(|told| *told += 1);
    }

    fn record(&self, event: &ServerEvent) -> Option<String> {
        let text = serde_json::to_string(event).ok()?;
        let mut kept = self.kept();
        kept.last += 1;
        let at = kept.last;
        kept.events.push_back((at, text));
        if kept.events.len() > KEPT_EVENTS {
            kept.events.pop_front();
        }
        let ServerEvent::Run { run, event } = event else { return None };
        if let EngineEvent::SessionStarted(id) = event {
            kept.sessions.insert(*run, id.0.clone());
            if let Some(text) = kept.asked.remove(run) {
                kept.openings.entry(id.0.clone()).or_insert(text);
            }
        }
        if event.is_terminal() {
            kept.running.remove(run);
            kept.asked.remove(run);
            return kept.sessions.remove(run);
        }
        kept.running.insert(*run);
        kept.sessions.get(run).cloned()
    }

    fn since(&self, after: u64) -> Told {
        let kept = self.kept();
        let oldest = kept.events.front().map_or(kept.last + 1, |(at, _)| *at);
        if after > kept.last || after + 1 < oldest {
            return Told::Lost;
        }
        let events: Vec<(u64, String)> = kept.events.iter().filter(|(at, _)| *at > after).cloned().collect();
        drop(kept);
        if events.is_empty() && self.closed() { Told::Ended } else { Told::Events(events) }
    }

    pub fn follow(self: &Arc<Self>, after: u64) -> Stream {
        self.kept().streams += 1;
        Stream { line: Arc::clone(self), changed: self.told.subscribe(), after }
    }
}

impl Stream {
    pub async fn next(&mut self) -> Option<Vec<(u64, String)>> {
        loop {
            self.changed.borrow_and_update();
            match self.line.since(self.after) {
                Told::Events(events) if !events.is_empty() => {
                    self.after = events.last().map_or(self.after, |(at, _)| *at);
                    return Some(events);
                }
                Told::Events(_) => self.changed.changed().await.ok()?,
                Told::Lost | Told::Ended => return None,
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut kept = self.line.kept();
        kept.streams = kept.streams.saturating_sub(1);
        kept.alone_since = Instant::now();
    }
}

#[derive(Debug, Default)]
pub struct Lines {
    open: Mutex<HashMap<String, Arc<Line>>>,
}

impl Lines {
    fn locked(&self) -> MutexGuard<'_, HashMap<String, Arc<Line>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, id: &str, line: Arc<Line>) {
        self.locked().insert(id.to_owned(), line);
    }

    pub fn of(&self, owner: &str, id: &str) -> Option<Arc<Line>> {
        self.locked().get(id).filter(|line| line.owner == owner).cloned()
    }

    pub fn held_by(&self, owner: &str) -> usize {
        self.locked().values().filter(|line| line.owner == owner).count()
    }

    pub fn forget(&self, id: &str) {
        self.locked().remove(id);
    }

    pub fn working(&self) -> usize {
        self.locked().values().filter(|line| !line.kept().running.is_empty()).count()
    }

    pub fn close_all(&self) {
        let open: Vec<Arc<Line>> = self.locked().values().cloned().collect();
        open.iter().for_each(|line| line.close());
    }

    pub fn is_empty(&self) -> bool {
        self.locked().is_empty()
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
