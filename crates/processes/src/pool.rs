use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use platform::memory::Pressure;
use serde_json::Value;

use super::launch::Launch;
use super::process::{Process, Started, which};

const TICK: Duration = Duration::from_millis(25);
const SWEEP_EVERY: Duration = Duration::from_secs(60);
const PRESSURE_EVERY: Duration = Duration::from_secs(10);
const SPARED: Duration = Duration::from_secs(60);
const SPARED_AT_WORST: Duration = Duration::from_secs(5);

static POOLS: Mutex<Vec<Weak<Inner>>> = Mutex::new(Vec::new());

enum State {
    Empty,
    Starting,
    Running { process: Arc<Process>, opened: Vec<Value>, used: Instant, idle: Duration, cools: bool },
    Failed { reason: String, at: Instant, retry: Duration },
}

#[derive(Default)]
struct Slot {
    state: Mutex<Option<State>>,
    changed: Condvar,
    busy: AtomicUsize,
}

impl Slot {
    fn touch(&self, process: &Arc<Process>) {
        if let Ok(mut state) = self.state.lock()
            && let Some(State::Running { process: running, used, .. }) = state.as_mut()
            && Arc::ptr_eq(running, process)
        {
            *used = Instant::now();
        }
    }
}

pub struct Lease {
    slot: Arc<Slot>,
    process: Arc<Process>,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease").field("process", &self.process.key()).finish_non_exhaustive()
    }
}

impl Lease {
    fn of(slot: Arc<Slot>, process: Arc<Process>) -> Self {
        slot.busy.fetch_add(1, Ordering::SeqCst);
        Self { slot, process }
    }

    pub const fn process(&self) -> &Arc<Process> {
        &self.process
    }

    pub fn touch(&self) {
        self.slot.touch(&self.process);
    }
}

impl std::ops::Deref for Lease {
    type Target = Process;

    fn deref(&self) -> &Process {
        &self.process
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.slot.touch(&self.process);
        self.slot.busy.fetch_sub(1, Ordering::SeqCst);
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Use {
    pub busy: bool,
    pub unused: Duration,
    pub port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub key: String,
    pub status: Status,
    pub used: Option<Use>,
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
        let mut state = slot.state.lock().map_err(|_| format!("{} is unavailable", spoken(key)))?;
        loop {
            match state.take().unwrap_or(State::Empty) {
                State::Running { process, opened, idle, cools, .. } if process.is_alive() => {
                    let ready = Opened::Ready { process: Arc::clone(&process), started, opened: opened.clone() };
                    *state = Some(State::Running { process, opened, used: Instant::now(), idle, cools });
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
                    state = slot.changed.wait_timeout(state, left).map_err(|_| format!("{} is unavailable", spoken(key)))?.0;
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

    pub fn lease(&self, key: &str) -> Option<Lease> {
        let slot = Arc::clone(self.inner.slots.lock().ok()?.get(key)?);
        let process = running(&slot)?;
        Some(Lease::of(slot, process))
    }

    pub fn lease_port(&self, port: u16) -> Option<Lease> {
        self.inner.lease_port(port)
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

    pub fn lease_port_under(&self, prefix: &str, port: u16) -> Option<Lease> {
        let slots: Vec<Arc<Slot>> = self.under(prefix).into_iter().map(|(_, slot)| slot).collect();
        leased_port(slots, port)
    }

    pub fn list_under(&self, prefix: &str) -> Vec<Found> {
        let now = Instant::now();
        let mut found: Vec<Found> = self
            .under(prefix)
            .into_iter()
            .map(|(key, slot)| Found { status: self.status(&key), used: used(&slot, now), key })
            .filter(|found| found.status != Status::Absent)
            .collect();
        found.sort_by(|a, b| a.key.cmp(&b.key));
        found
    }

    fn under(&self, prefix: &str) -> Vec<(String, Arc<Slot>)> {
        let Ok(slots) = self.inner.slots.lock() else { return Vec::new() };
        let of_prefix = slots.iter().filter(|(key, _)| key.starts_with(prefix));
        of_prefix.map(|(key, slot)| (key.clone(), Arc::clone(slot))).collect()
    }

    pub fn stop_unused(&self, key: &str, unused: Duration, wait: Duration, stop: &AtomicBool) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            if self.stopped_unused(key, unused) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || stop.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(left.min(TICK));
        }
    }

    fn stopped_unused(&self, key: &str, unused: Duration) -> bool {
        let Ok(mut slots) = self.inner.slots.lock() else { return false };
        let Some(slot) = slots.get(key).cloned() else { return true };
        let Ok(mut state) = slot.state.try_lock() else { return false };
        let free = match state.as_ref() {
            Some(State::Starting) => false,
            Some(State::Running { process, used, .. }) if process.is_alive() => {
                let held = slot.busy.load(Ordering::SeqCst) > 0 || Arc::strong_count(process) > 1;
                !held && used.elapsed() >= unused
            }
            _ => true,
        };
        let being_opened = Arc::strong_count(&slot) > 2;
        let free = free && !being_opened;
        if free {
            slots.remove(key);
            let ending = state.take();
            drop(state);
            drop(slots);
            drop(ending);
        }
        free
    }

    pub fn stop(&self, key: &str) {
        let removed = self.inner.slots.lock().ok().and_then(|mut slots| slots.remove(key));
        if let Some(slot) = removed
            && let Ok(mut state) = slot.state.lock()
            && !matches!(state.as_ref(), Some(State::Starting))
        {
            ended(state.take());
        }
    }

    pub fn stop_all(&self) {
        let removed: Vec<Arc<Slot>> =
            self.inner.slots.lock().map(|mut slots| slots.drain().map(|(_, slot)| slot).collect()).unwrap_or_default();
        for slot in removed {
            if let Ok(mut state) = slot.state.lock()
                && !matches!(state.as_ref(), Some(State::Starting))
            {
                ended(state.take());
            }
        }
    }

    pub fn sweep(&self, now: Instant) {
        self.inner.sweep(now);
    }

    #[cfg(test)]
    pub(crate) fn cool(&self, pressure: Pressure, now: Instant) -> Option<String> {
        self.inner.cool(pressure, now)
    }

    fn keep_sweeping(&self) {
        if self.sweeping.swap(true, Ordering::Relaxed) {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        if let Ok(mut pools) = POOLS.lock() {
            pools.retain(|pool| pool.strong_count() > 0);
            pools.push(Weak::clone(&inner));
        }
        let spawned = std::thread::Builder::new().name(format!("{}-process-sweep", brand::COMMAND)).spawn(move || {
            let mut swept = Instant::now();
            loop {
                std::thread::sleep(PRESSURE_EVERY);
                let Some(inner) = inner.upgrade() else { return };
                if swept.elapsed() >= SWEEP_EVERY {
                    inner.sweep(Instant::now());
                    swept = Instant::now();
                }
                if inner.may_cool() {
                    inner.cool(platform::memory::pressure(), Instant::now());
                }
            }
        });
        if let Err(error) = spawned {
            tracing::warn!(%error, "idle processes are not stopped");
        }
    }
}

fn ended(state: Option<State>) {
    if let Some(State::Running { process, .. }) = state
        && Arc::strong_count(&process) > 1
    {
        process.kill();
    }
}

pub fn lease_url(url: &str) -> Option<Lease> {
    let address = url::Url::parse(url).ok()?;
    let here = match address.host()? {
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    let port = address.port_or_known_default().filter(|_| here)?;
    let pools: Vec<Arc<Inner>> = POOLS.lock().ok()?.iter().filter_map(Weak::upgrade).collect();
    pools.iter().find_map(|pool| pool.lease_port(port))
}

impl Inner {
    fn lease_port(&self, port: u16) -> Option<Lease> {
        leased_port(self.slots.lock().ok()?.values().cloned().collect(), port)
    }

    fn may_cool(&self) -> bool {
        let Ok(slots) = self.slots.lock() else { return false };
        slots.values().any(|slot| slot.state.try_lock().is_ok_and(|state| matches!(state.as_ref(), Some(State::Running { cools: true, .. }))))
    }

    fn cool(&self, pressure: Pressure, now: Instant) -> Option<String> {
        let spared = match pressure {
            Pressure::Normal => return None,
            Pressure::Warning => SPARED,
            Pressure::Critical => SPARED_AT_WORST,
        };
        let mut slots = self.slots.lock().ok()?;
        let unused = |slot: &Arc<Slot>| {
            let state = slot.state.try_lock().ok()?;
            let Some(State::Running { process, used, cools: true, .. }) = state.as_ref() else { return None };
            let free = slot.busy.load(Ordering::SeqCst) == 0 && Arc::strong_count(process) == 1 && Arc::strong_count(slot) == 1;
            let unused = now.saturating_duration_since(*used);
            (free && unused >= spared).then_some(unused)
        };
        let longest = slots.iter().filter_map(|(key, slot)| Some((unused(slot)?, key.clone()))).max()?;
        let removed = slots.remove(&longest.1)?;
        drop(slots);
        let ending = removed.state.lock().ok().and_then(|mut state| state.take());
        drop(ending);
        tracing::info!(process = spoken(&longest.1), unused_seconds = longest.0.as_secs(), ?pressure, "a process nobody uses was stopped because memory is short");
        Some(longest.1)
    }

    fn sweep(&self, now: Instant) {
        let Ok(mut slots) = self.slots.lock() else { return };
        let mut ended = Vec::new();
        slots.retain(|_, slot| {
            let Ok(mut state) = slot.state.try_lock() else { return true };
            let gone = match state.as_ref() {
                None | Some(State::Empty) => true,
                Some(State::Starting) => false,
                Some(State::Running { process, used, idle, .. }) => {
                    let free = slot.busy.load(Ordering::SeqCst) == 0 && Arc::strong_count(process) == 1;
                    !process.is_alive() || (free && now.saturating_duration_since(*used) >= *idle)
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

fn leased_port(slots: Vec<Arc<Slot>>, port: u16) -> Option<Lease> {
    slots.into_iter().find_map(|slot| {
        let process = listening(&slot, port)?;
        Some(Lease::of(slot, process))
    })
}

fn used(slot: &Slot, now: Instant) -> Option<Use> {
    let state = slot.state.lock().ok()?;
    match state.as_ref()? {
        State::Running { process, used, .. } if process.is_alive() => {
            let busy = slot.busy.load(Ordering::SeqCst) > 0 || Arc::strong_count(process) > 1;
            Some(Use { busy, unused: now.saturating_duration_since(*used), port: process.port() })
        }
        _ => None,
    }
}

fn spoken(key: &str) -> &str {
    key.rsplit('\u{0}').next().unwrap_or(key)
}

fn listening(slot: &Slot, port: u16) -> Option<Arc<Process>> {
    let mut state = slot.state.lock().ok()?;
    match state.as_mut()? {
        State::Running { process, used, .. } if process.port() == Some(port) && process.is_alive() => {
            *used = Instant::now();
            Some(Arc::clone(process))
        }
        _ => None,
    }
}

fn running(slot: &Slot) -> Option<Arc<Process>> {
    let mut state = slot.state.lock().ok()?;
    match state.as_mut()? {
        State::Running { process, used, .. } if process.is_alive() => {
            *used = Instant::now();
            Some(Arc::clone(process))
        }
        _ => None,
    }
}

fn start(key: &str, launch: Launch, slot: Arc<Slot>) {
    let name = spoken(key).to_owned();
    let unstarted = Arc::clone(&slot);
    let retry = launch.retry();
    let work = move || {
        let never = AtomicBool::new(false);
        let begun = which(&launch.command)
            .ok_or_else(|| format!("{} could not start: it is not on PATH", launch.command))
            .and_then(|program| Process::spawn(&name, &launch, &program, &never));
        let state = match begun {
            Ok(Started { process, opened }) => {
                let (idle, cools) = (launch.idle(), launch.cools_under_pressure);
                State::Running { process: Arc::new(process), opened, used: Instant::now(), idle, cools }
            }
            Err(reason) => State::Failed { reason, at: Instant::now(), retry: launch.retry() },
        };
        settle(&slot, state);
    };
    let thread = std::thread::Builder::new().name(format!("{}-process-start", brand::COMMAND));
    if let Err(error) = thread.spawn(work) {
        let reason = format!("{} could not start: {error}", spoken(key));
        settle(&unstarted, State::Failed { reason, at: Instant::now(), retry });
    }
}

fn settle(slot: &Slot, state: State) {
    if let Ok(mut current) = slot.state.lock() {
        *current = Some(state);
    }
    slot.changed.notify_all();
}
