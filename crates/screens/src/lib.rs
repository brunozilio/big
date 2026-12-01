use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    pub quality: u32,
    pub frames_per_second: u32,
    pub in_flight: u32,
}

impl Quality {
    pub fn configured() -> Self {
        Self {
            width: number(brand::screens::WIDTH.get(), 960),
            height: number(brand::screens::HEIGHT.get(), 720),
            quality: number(brand::screens::QUALITY.get(), 60).min(100),
            frames_per_second: number(brand::screens::FRAMES_PER_SECOND.get(), 15),
            in_flight: number(brand::screens::IN_FLIGHT.get(), 4),
        }
    }
}

fn number(text: &str, default: u32) -> u32 {
    text.trim().parse().ok().filter(|value| *value > 0).unwrap_or(default)
}

pub fn idle() -> Duration {
    Duration::from_secs(u64::from(number(brand::screens::IDLE_SECONDS.get(), 45)))
}

pub trait Source: Send + Sync {
    fn watch(&self, key: &str, quality: Option<Quality>);
    fn focus(&self, key: &str, person: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Screen {
    pub id: String,
    pub kind: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub data: String,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Pointer {
    pub x: f64,
    pub y: f64,
    pub count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub frame: Option<Arc<Frame>>,
    pub frames: u64,
    pub title: String,
    pub place: String,
    pub pointer: Option<Pointer>,
    pub ended: bool,
}

struct Entry {
    screen: Screen,
    session: String,
    key: String,
    source: Arc<dyn Source>,
    shown: watch::Sender<Shown>,
    watchers: usize,
    used: Instant,
    frames: u64,
}

type Changed = Arc<dyn Fn(&str, &[Screen]) + Send + Sync>;

#[derive(Default)]
struct State {
    next: u64,
    open: HashMap<String, Entry>,
    changed: Option<Changed>,
}

#[derive(Clone, Default)]
pub struct Screens(Arc<Mutex<State>>);

impl std::fmt::Debug for Screens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screens").finish_non_exhaustive()
    }
}

pub struct Watching {
    screens: Screens,
    id: String,
    pub shown: watch::Receiver<Shown>,
}

impl std::fmt::Debug for Watching {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watching").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.screens.left(&self.id);
    }
}

fn listed(state: &State, session: &str) -> Vec<Screen> {
    let mut found: Vec<Screen> =
        state.open.values().filter(|entry| entry.session == session).map(|entry| entry.screen.clone()).collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

impl Screens {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn on_change(&self, changed: impl Fn(&str, &[Screen]) + Send + Sync + 'static) {
        self.state().changed = Some(Arc::new(changed));
    }

    fn tell(&self, session: &str) {
        let (changed, screens) = {
            let state = self.state();
            (state.changed.clone(), listed(&state, session))
        };
        if let Some(changed) = changed {
            changed(session, &screens);
        }
    }

    pub fn of(&self, session: &str) -> Vec<Screen> {
        listed(&self.state(), session)
    }

    pub fn used(&self, kind: &str, key: &str, session: &str, source: Arc<dyn Source>) {
        let mut state = self.state();
        let known = state.open.values_mut().find(|entry| {
            entry.screen.kind == kind && entry.key == key && entry.session == session
        });
        if let Some(entry) = known {
            entry.used = Instant::now();
            entry.source = Arc::clone(&source);
            let watched = entry.watchers > 0;
            drop(state);
            if watched {
                source.watch(key, Some(Quality::configured()));
            }
            return;
        }
        drop(state);
        self.end(|entry| entry.screen.kind == kind && entry.session == session);
        let mut state = self.state();
        state.next += 1;
        let id = format!("{kind}-{}", state.next);
        let entry = Entry {
            screen: Screen { id: id.clone(), kind: kind.to_owned() },
            session: session.to_owned(),
            key: key.to_owned(),
            source,
            shown: watch::Sender::new(Shown::default()),
            watchers: 0,
            used: Instant::now(),
            frames: 0,
        };
        state.open.insert(id, entry);
        drop(state);
        self.tell(session);
    }

    fn show(&self, kind: &str, key: &str, change: impl FnOnce(&mut Shown)) -> bool {
        let state = self.state();
        let Some(entry) = state.open.values().find(|entry| entry.screen.kind == kind && entry.key == key) else {
            return false;
        };
        entry.shown.send_modify(change);
        true
    }

    pub fn frame(&self, kind: &str, key: &str, frame: Frame) -> bool {
        self.show(kind, key, |shown| {
            shown.frame = Some(Arc::new(frame));
            shown.frames += 1;
        })
    }

    pub fn named(&self, kind: &str, key: &str, title: &str, place: &str) -> bool {
        self.show(kind, key, |shown| {
            title.clone_into(&mut shown.title);
            place.clone_into(&mut shown.place);
        })
    }

    pub fn pointed(&self, kind: &str, key: &str, x: f64, y: f64) -> bool {
        let inside = |value: f64| (0.0..=1.0).contains(&value);
        inside(x)
            && inside(y)
            && self.show(kind, key, |shown| {
                let count = shown.pointer.map_or(0, |pointer| pointer.count) + 1;
                shown.pointer = Some(Pointer { x, y, count });
            })
    }

    pub fn watch(&self, session: &str, id: &str) -> Option<Watching> {
        let mut state = self.state();
        let entry = state.open.get_mut(id).filter(|entry| entry.session == session)?;
        entry.watchers += 1;
        let first = (entry.watchers == 1).then(|| (Arc::clone(&entry.source), entry.key.clone()));
        let shown = entry.shown.subscribe();
        drop(state);
        if let Some((source, key)) = first {
            source.watch(&key, Some(Quality::configured()));
        }
        Some(Watching { screens: self.clone(), id: id.to_owned(), shown })
    }

    fn left(&self, id: &str) {
        let mut state = self.state();
        let Some(entry) = state.open.get_mut(id) else { return };
        entry.watchers = entry.watchers.saturating_sub(1);
        let last = (entry.watchers == 0).then(|| (Arc::clone(&entry.source), entry.key.clone()));
        drop(state);
        if let Some((source, key)) = last {
            source.watch(&key, None);
        }
    }

    pub fn focus(&self, session: &str, id: &str, person: &str) -> Option<Result<(), String>> {
        let state = self.state();
        let entry = state.open.get(id).filter(|entry| entry.session == session)?;
        let (source, key) = (Arc::clone(&entry.source), entry.key.clone());
        drop(state);
        Some(source.focus(&key, person))
    }

    pub fn sweep(&self, idle: Duration) {
        self.end(|entry| entry.used.elapsed() >= idle);
        for (source, key) in self.still() {
            source.watch(&key, Some(Quality::configured()));
        }
    }

    fn still(&self) -> Vec<(Arc<dyn Source>, String)> {
        let mut state = self.state();
        let mut still = Vec::new();
        for entry in state.open.values_mut() {
            let frames = entry.shown.borrow().frames;
            if entry.watchers > 0 && frames == entry.frames {
                still.push((Arc::clone(&entry.source), entry.key.clone()));
            }
            entry.frames = frames;
        }
        still
    }

    fn end(&self, over: impl Fn(&Entry) -> bool) {
        let gone: Vec<Entry> = {
            let mut state = self.state();
            let ids: Vec<String> =
                state.open.iter().filter(|(_, entry)| over(entry)).map(|(id, _)| id.clone()).collect();
            ids.iter().filter_map(|id| state.open.remove(id)).collect()
        };
        for entry in gone {
            entry.shown.send_modify(|shown| shown.ended = true);
            if entry.watchers > 0 {
                entry.source.watch(&entry.key, None);
            }
            self.tell(&entry.session);
        }
    }
}

#[cfg(test)]
mod tests;
