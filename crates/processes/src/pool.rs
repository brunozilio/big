use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::launch::Launch;
use super::process::{Process, Started, which};

const TICK: Duration = Duration::from_millis(25);
const SWEEP_EVERY: Duration = Duration::from_secs(60);

enum State {
    Empty,
    Starting,
    Running { process: Arc<Process>, opened: Vec<Value>, used: Instant, idle: Duration },
    Failed { reason: String, at: Instant, retry: Duration },
}

#[derive(Default)]
struct Slot {
    state: Mutex<Option<State>>,
    changed: Condvar,
}

#[derive(Default)]
struct Inner {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

#[derive(Default)]
pub struct Pool {
    inner: Arc<Inner>,
    sweeping: AtomicBool,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Starting,
    Failed,
    Absent,
}

impl Status {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Starting => "starting",
            Self::Failed => "failed",
            Self::Absent => "absent",
        }
    }
}

#[derive(Debug)]
pub enum Opened {
    Ready { process: Arc<Process>, started: bool, opened: Vec<Value> },
    Starting,
}

impl Pool {
    pub fn open(&self, key: &str, launch: &Launch, wait: Duration, stop: &AtomicBool) -> Result<Opened, String> {
        self.keep_sweeping();
        let slot = self.slot(key)?;
        let deadline = Instant::now() + wait;
        let mut started = false;
        let mut state = slot.state.lock().map_err(|_| format!("{key} is unavailable"))?;
        loop {
            match state.take().unwrap_or(State::Empty) {
                State::Running { process, opened, idle, .. } if process.is_alive() => {
                    let ready = Opened::Ready { process: Arc::clone(&process), started, opened: opened.clone() };
                    *state = Some(State::Running { process, opened, used: Instant::now(), idle });
                    return Ok(ready);
                }
                State::Failed { reason, at, retry } if at.elapsed() < retry => {
                    *state = Some(State::Failed { reason: reason.clone(), at, retry });
                    return Err(reason);
                }
                State::Starting => {
                    *state = Some(State::Starting);
                    if Instant::now() >= deadline {
                        return Ok(Opened::Starting);
                    }
                    if stop.load(Ordering::Relaxed) {
                        return Err("cancelled".into());
                    }
                    let left = deadline.saturating_duration_since(Instant::now()).min(TICK * 4);
                    state = slot.changed.wait_timeout(state, left).map_err(|_| format!("{key} is unavailable"))?.0;
                }
                State::Empty | State::Running { .. } | State::Failed { .. } => {
                    *state = Some(State::Starting);
                    started = true;
                    start(key, launch.clone(), Arc::clone(&slot));
                }
            }
        }
    }

    fn slot(&self, key: &str) -> Result<Arc<Slot>, String> {
        let mut slots = self.inner.slots.lock().map_err(|_| "the processes are unavailable".to_owned())?;
        Ok(Arc::clone(slots.entry(key.to_owned()).or_default()))
    }

    pub fn get(&self, key: &str) -> Option<Arc<Process>> {
        let slot = Arc::clone(self.inner.slots.lock().ok()?.get(key)?);
        let mut state = slot.state.lock().ok()?;
        match state.as_mut()? {
            State::Running { process, used, .. } if process.is_alive() => {
                *used = Instant::now();
                Some(Arc::clone(process))
            }
            _ => None,
        }
    }

    pub fn status(&self, key: &str) -> Status {
        let Some(slot) = self.inner.slots.lock().ok().and_then(|slots| slots.get(key).cloned()) else {
            return Status::Absent;
        };
        let Ok(state) = slot.state.lock() else { return Status::Absent };
        match state.as_ref() {
            Some(State::Running { process, .. }) if process.is_alive() => Status::Running,
            Some(State::Starting) => Status::Starting,
            Some(State::Failed { at, retry, .. }) if at.elapsed() < *retry => Status::Failed,
            _ => Status::Absent,
        }
    }

    pub fn stop(&self, key: &str) {
        let removed = self.inner.slots.lock().ok().and_then(|mut slots| slots.remove(key));
        if let Some(slot) = removed
            && let Ok(mut state) = slot.state.lock()
            && !matches!(state.as_ref(), Some(State::Starting))
        {
            state.take();
        }
    }

    pub fn stop_all(&self) {
        let removed: Vec<Arc<Slot>> =
            self.inner.slots.lock().map(|mut slots| slots.drain().map(|(_, slot)| slot).collect()).unwrap_or_default();
        for slot in removed {
            if let Ok(mut state) = slot.state.lock()
                && !matches!(state.as_ref(), Some(State::Starting))
            {
                state.take();
            }
        }
    }

    pub fn sweep(&self, now: Instant) {
        self.inner.sweep(now);
    }

    fn keep_sweeping(&self) {
        if self.sweeping.swap(true, Ordering::Relaxed) {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new().name(format!("{}-process-sweep", brand::COMMAND)).spawn(move || {
            loop {
                std::thread::sleep(SWEEP_EVERY);
                let Some(inner) = inner.upgrade() else { return };
                inner.sweep(Instant::now());
            }
        });
        if let Err(error) = spawned {
            tracing::warn!(%error, "idle processes are not stopped");
        }
    }
}

impl Inner {
    fn sweep(&self, now: Instant) {
        let Ok(mut slots) = self.slots.lock() else { return };
        let mut ended = Vec::new();
        slots.retain(|_, slot| {
            let Ok(mut state) = slot.state.try_lock() else { return true };
            let gone = match state.as_ref() {
                None | Some(State::Empty) => true,
                Some(State::Starting) => false,
                Some(State::Running { process, used, idle, .. }) => {
                    !process.is_alive()
                        || (Arc::strong_count(process) == 1 && now.saturating_duration_since(*used) >= *idle)
                }
                Some(State::Failed { at, retry, .. }) => now.saturating_duration_since(*at) >= *retry,
            };
            if gone {
                ended.extend(state.take());
            }
            !gone
        });
        drop(slots);
        drop(ended);
    }
}

fn start(key: &str, launch: Launch, slot: Arc<Slot>) {
    let name = key.to_owned();
    let unstarted = Arc::clone(&slot);
    let retry = launch.retry();
    let work = move || {
        let never = AtomicBool::new(false);
        let begun = which(&launch.command)
            .ok_or_else(|| format!("{} could not start: it is not on PATH", launch.command))
            .and_then(|program| Process::spawn(&name, &launch, &program, &never));
        let state = match begun {
            Ok(Started { process, opened }) => {
                State::Running { process: Arc::new(process), opened, used: Instant::now(), idle: launch.idle() }
            }
            Err(reason) => State::Failed { reason, at: Instant::now(), retry: launch.retry() },
        };
        settle(&slot, state);
    };
    let thread = std::thread::Builder::new().name(format!("{}-process-start", brand::COMMAND));
    if let Err(error) = thread.spawn(work) {
        let reason = format!("{key} could not start: {error}");
        settle(&unstarted, State::Failed { reason, at: Instant::now(), retry });
    }
}

fn settle(slot: &Slot, state: State) {
    if let Ok(mut current) = slot.state.lock() {
        *current = Some(state);
    }
    slot.changed.notify_all();
}
