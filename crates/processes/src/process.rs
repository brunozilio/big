use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, SendTimeoutError, Sender, bounded, unbounded};
use platform::Child;
use platform::child::{Spawn, Stderr, last_lines};
use serde_json::{Value, json};

use super::framing::Framing;
use super::kept::Kept;
use super::launch::{Answer, Launch, Message};

const STARTUP: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(25);
const CLOSING_WAIT: Duration = Duration::from_secs(2);
const EXIT_WAIT: Duration = Duration::from_secs(1);
const STDERR_LINES: usize = 5;
const QUEUED_AT_MOST: usize = 64;
const NOT_READING_AFTER: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Result(Value),
    Error { code: Option<i64>, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    Busy(String),
    Failed(String),
}

struct Wire {
    name: String,
    framing: Framing,
    input: Sender<Vec<u8>>,
    pending: Mutex<HashMap<u64, Sender<Reply>>>,
    kept: Mutex<Kept>,
    arrived: Condvar,
    alive: Arc<AtomicBool>,
    answers: BTreeMap<String, Answer>,
}

pub struct Process {
    key: String,
    wire: Option<Arc<Wire>>,
    next: AtomicU64,
    child: Child,
    closing: Vec<Message>,
    port: Option<u16>,
    state: Mutex<Value>,
    counters: Mutex<HashMap<String, u64>>,
}

impl std::fmt::Debug for Process {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Process").field("key", &self.key).finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Started {
    pub process: Process,
    pub opened: Vec<Value>,
}

impl Process {
    pub fn spawn(key: &str, launch: &Launch, program: &Path, stop: &AtomicBool) -> Result<Started, String> {
        let port = if launch.port { Some(super::ready::free_port()?) } else { None };
        let launch = port.map_or_else(|| launch.clone(), |port| launch.with_port(port));
        let mut command = platform::command(program);
        command.args(&launch.args).envs(&launch.env).current_dir(&launch.cwd).stdin(Stdio::piped());
        command.stdout(if launch.framing.is_some() { Stdio::piped() } else { Stdio::null() });
        let could_not = |error: std::io::Error| format!("{} could not start: {error}", launch.command);
        platform::confine::confined_in(&mut command, &launch.cwd).map_err(could_not)?;
        let child =
            Child::spawn_with(&mut command, Spawn { stderr: Stderr::Tail, ..Spawn::default() }).map_err(could_not)?;
        let wire = match launch.framing {
            Some(framing) => Some(connect(key, framing, &child, &launch)?),
            None => None,
        };
        let process = Self {
            key: key.to_owned(),
            wire,
            next: AtomicU64::new(1),
            child,
            closing: launch.closing.clone(),
            port,
            state: Mutex::new(Value::Null),
            counters: Mutex::default(),
        };
        let opened = process.open(&launch.opening, stop)?;
        if let (Some(ready), Some(port)) = (&launch.ready, port) {
            let alive = || process.is_alive();
            super::ready::wait_http(port, &ready.http, Duration::from_secs(ready.seconds), &alive, stop)
                .map_err(|why| process.stopped_with(&why))?;
        }
        Ok(Started { process, opened })
    }

    fn open(&self, opening: &[Message], stop: &AtomicBool) -> Result<Vec<Value>, String> {
        let mut opened = Vec::new();
        for message in opening {
            if message.notify {
                self.notify(&message.method, message.params.clone())?;
                continue;
            }
            match self.request(&message.method, message.params.clone(), stop, STARTUP) {
                Ok(Reply::Result(result)) => opened.push(result),
                Ok(Reply::Error { message: said, .. }) => {
                    return Err(format!("{} refused {}: {said}", self.key, message.method));
                }
                Err(RequestError::Busy(why) | RequestError::Failed(why)) => return Err(why),
            }
        }
        Ok(opened)
    }

    pub(crate) fn kill(&self) {
        self.child.kill();
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn is_alive(&self) -> bool {
        let talking = self.wire.as_ref().is_none_or(|wire| wire.alive.load(Ordering::Relaxed));
        talking && self.child.is_alive()
    }

    pub fn output(&self) -> String {
        last_lines(&self.child.stderr_tail(), STDERR_LINES)
    }

    fn stopped(&self) -> String {
        let said = self.output();
        if said.is_empty() { format!("{} stopped", self.key) } else { format!("{} stopped: {said}", self.key) }
    }

    fn stopped_with(&self, why: &str) -> String {
        let said = self.output();
        if said.is_empty() { format!("{}: {why}", self.key) } else { format!("{}: {why}: {said}", self.key) }
    }

    fn wire(&self) -> Result<&Arc<Wire>, String> {
        self.wire.as_ref().ok_or_else(|| format!("{} takes no messages", self.key))
    }

    pub fn request(
        &self,
        method: &str,
        params: Value,
        stop: &AtomicBool,
        wait: Duration,
    ) -> Result<Reply, RequestError> {
        let wire = self.wire().map_err(RequestError::Failed)?;
        if !self.is_alive() {
            return Err(RequestError::Failed(self.stopped()));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, answer) = unbounded();
        wire.pending.lock().map_err(|_| RequestError::Failed(format!("{} is unavailable", self.key)))?.insert(id, send);
        let mut message = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if !params.is_null() {
            message["params"] = params;
        }
        let sent = wire.send(&message).map_err(|_| self.stopped());
        let answered = sent.map_err(RequestError::Failed).and_then(|()| self.wait(&answer, stop, wait));
        if let Ok(mut pending) = wire.pending.lock() {
            pending.remove(&id);
        }
        answered
    }

    fn wait(&self, answer: &Receiver<Reply>, stop: &AtomicBool, wait: Duration) -> Result<Reply, RequestError> {
        let deadline = Instant::now() + wait;
        loop {
            match answer.recv_timeout(TICK) {
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Disconnected) => return Err(RequestError::Failed(self.stopped())),
                Err(RecvTimeoutError::Timeout) if !self.is_alive() => return Err(RequestError::Failed(self.stopped())),
                Err(RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => {
                    return Err(RequestError::Failed("cancelled".into()));
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() > deadline => {
                    let seconds = wait.as_secs_f64();
                    return Err(RequestError::Busy(format!("{} did not answer in {seconds:.0}s", self.key)));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let mut message = json!({"jsonrpc": "2.0", "method": method});
        if !params.is_null() {
            message["params"] = params;
        }
        self.wire()?.send(&message).map_err(|_| self.stopped())
    }

    pub fn wait_for(&self, method: &str, matched: &Matching, wait: Duration, stop: &AtomicBool) -> Option<Value> {
        let wire = self.wire.as_ref()?;
        let deadline = Instant::now() + wait;
        let mut kept = wire.kept.lock().ok()?;
        loop {
            if let Some(found) = kept.find(method, |params| matched.fits(params)) {
                return Some(found);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if !self.is_alive() || stop.load(Ordering::Relaxed) {
                return None;
            }
            kept = wire.arrived.wait_timeout(kept, left.min(TICK * 4)).ok()?.0;
        }
    }

    pub fn kept(&self, method: &str) -> Vec<Value> {
        let kept = self.wire.as_ref().and_then(|wire| wire.kept.lock().ok().map(|kept| kept.all(method)));
        kept.unwrap_or_default()
    }

    pub fn forget(&self, method: &str, by: &Value) {
        if let Some(mut kept) = self.wire.as_ref().and_then(|wire| wire.kept.lock().ok()) {
            kept.forget(method, by);
        }
    }

    pub fn state(&self) -> Value {
        self.state.lock().map(|state| state.clone()).unwrap_or(Value::Null)
    }

    pub fn set_state(&self, value: Value) {
        if let Ok(mut state) = self.state.lock() {
            *state = value;
        }
    }

    pub fn next(&self, name: &str) -> u64 {
        let Ok(mut counters) = self.counters.lock() else { return 0 };
        let counter = counters.entry(name.to_owned()).or_insert(0);
        *counter += 1;
        *counter
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Matching {
    pub equal: Vec<(String, Value)>,
    pub at_least: Vec<(String, f64)>,
}

impl Matching {
    fn fits(&self, params: &Value) -> bool {
        let equal = self.equal.iter().all(|(path, value)| super::kept::at(params, path) == Some(value));
        let at_least = self.at_least.iter().all(|(path, least)| {
            super::kept::at(params, path).and_then(Value::as_f64).is_none_or(|found| found >= *least)
        });
        equal && at_least
    }
}

fn connect(key: &str, framing: Framing, child: &Child, launch: &Launch) -> Result<Arc<Wire>, String> {
    let input = child.take_stdin().ok_or_else(|| format!("{key} has no input"))?;
    let output = child.take_stdout().ok_or_else(|| format!("{key} has no output"))?;
    let alive = Arc::new(AtomicBool::new(true));
    let wire = Arc::new(Wire {
        name: key.to_owned(),
        framing,
        input: writing(key, input, Arc::clone(&alive))?,
        pending: Mutex::default(),
        kept: Mutex::new(Kept::new(launch.keep.clone())),
        arrived: Condvar::new(),
        alive,
        answers: launch.answers.clone(),
    });
    let reading = Arc::clone(&wire);
    std::thread::Builder::new()
        .name(format!("{}-process-read", brand::COMMAND))
        .spawn(move || reading.read_all(BufReader::new(output)))
        .map_err(|error| error.to_string())?;
    Ok(wire)
}

fn writing(
    key: &str,
    mut writer: impl Write + Send + 'static,
    alive: Arc<AtomicBool>,
) -> Result<Sender<Vec<u8>>, String> {
    let (input, queued) = bounded::<Vec<u8>>(QUEUED_AT_MOST);
    std::thread::Builder::new()
        .name(format!("{}-process-write", brand::COMMAND))
        .spawn(move || {
            for message in queued {
                if writer.write_all(&message).and_then(|()| writer.flush()).is_err() {
                    alive.store(false, Ordering::Relaxed);
                    return;
                }
            }
        })
        .map_err(|error| format!("{key}: {error}"))?;
    Ok(input)
}

impl Wire {
    fn send(&self, message: &Value) -> Result<(), String> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(format!("{} stopped", self.name));
        }
        let mut framed = Vec::new();
        self.framing.write(&mut framed, message).map_err(|error| format!("{}: {error}", self.name))?;
        self.input.send_timeout(framed, NOT_READING_AFTER).map_err(|error| {
            self.alive.store(false, Ordering::Relaxed);
            match error {
                SendTimeoutError::Timeout(_) => format!("{} stopped reading what it is sent", self.name),
                SendTimeoutError::Disconnected(_) => format!("{} stopped", self.name),
            }
        })
    }

    fn read_all(&self, mut reader: impl std::io::BufRead) {
        while let Ok(Some(message)) = self.framing.read(&mut reader) {
            self.route(message);
        }
        self.alive.store(false, Ordering::Relaxed);
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
        self.arrived.notify_all();
    }

    fn route(&self, message: Value) {
        match (message["method"].as_str(), message.get("id")) {
            (Some(method), Some(id)) => {
                let result =
                    self.answers.get(method).map_or(Value::Null, |answer| answered(answer, &message["params"]));
                let _ = self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some(method), None) => {
                if let Ok(mut kept) = self.kept.lock()
                    && kept.keep(method, &message["params"])
                {
                    drop(kept);
                    self.arrived.notify_all();
                }
            }
            (None, Some(id)) => self.reply(id.as_u64(), &message),
            (None, None) => {}
        }
    }

    fn reply(&self, id: Option<u64>, message: &Value) {
        let Some(id) = id else { return };
        let reply = match message.get("error") {
            Some(error) => Reply::Error {
                code: error["code"].as_i64(),
                message: error["message"].as_str().unwrap_or("failed").to_owned(),
            },
            None => Reply::Result(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        let waiting = self.pending.lock().ok().and_then(|mut pending| pending.remove(&id));
        if let Some(waiting) = waiting {
            let _ = waiting.send(reply);
        }
    }
}

fn answered(answer: &Answer, params: &Value) -> Value {
    match &answer.each {
        Some(path) => {
            let count = super::kept::at(params, path).and_then(Value::as_array).map_or(0, Vec::len);
            Value::Array(vec![answer.result.clone(); count])
        }
        None => answer.result.clone(),
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.is_alive() || self.wire.is_none() || self.closing.is_empty() {
            return;
        }
        let never = AtomicBool::new(false);
        for message in std::mem::take(&mut self.closing) {
            if message.notify {
                let _ = self.notify(&message.method, message.params);
            } else {
                let _ = self.request(&message.method, message.params, &never, CLOSING_WAIT);
            }
        }
        self.child.wait_until(Instant::now() + EXIT_WAIT);
    }
}

pub fn which(command: &str) -> Option<std::path::PathBuf> {
    let given = Path::new(command);
    if given.components().count() > 1 || given.is_absolute() {
        return given.is_file().then(|| given.to_path_buf());
    }
    let dirs: Vec<std::path::PathBuf> =
        std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    domain::executable::find(std::env::consts::OS, &[command], &dirs, Path::is_file)
}
