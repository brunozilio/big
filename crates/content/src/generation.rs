use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub type Modules = Vec<(String, String)>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generation {
    pub packages: u64,
    pub edits: i64,
    pub print: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Same,
    Behind,
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Behind {
    pub wanted: Generation,
    pub here: Generation,
}

impl std::fmt::Display for Behind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |one: &Generation| format!("packages {} and edits {}", one.packages, one.edits);
        write!(
            f,
            "this server has not installed the content it needs yet ({}; it needs {}); try again",
            shown(&self.here),
            shown(&self.wanted)
        )
    }
}

impl std::error::Error for Behind {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub generation: Generation,
    pub modules: Modules,
}

pub trait Pins: Send + Sync {
    fn pinned(&self, item: &str) -> Result<Option<Pin>, String>;
    fn pin(&self, item: &str, pin: &Pin) -> Result<Pin, String>;
    fn forget(&self, item: &str) -> Result<(), String>;
}

type Ask = Arc<dyn Fn() + Send + Sync>;

static CURRENT: Mutex<Option<Generation>> = Mutex::new(None);
static MOVED: Condvar = Condvar::new();
static ASK: RwLock<Option<Ask>> = RwLock::new(None);
static PINS: RwLock<Option<Arc<dyn Pins>>> = RwLock::new(None);

impl Generation {
    pub fn standing(&self, wanted: &Generation) -> Standing {
        if self.packages < wanted.packages || self.edits < wanted.edits {
            Standing::Behind
        } else if self.print == wanted.print {
            Standing::Same
        } else {
            Standing::Moved
        }
    }
}

pub fn current() -> Option<Generation> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn loaded(generation: Generation) {
    *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = Some(generation);
    MOVED.notify_all();
}

pub fn asked_by(ask: Ask) {
    *ASK.write().unwrap_or_else(PoisonError::into_inner) = Some(ask);
}

pub fn reached(wanted: &Generation, wait: Duration) -> Result<(), Behind> {
    let deadline = Instant::now() + wait;
    let mut asked = false;
    let mut held = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let Some(here) = held.clone() else { return Ok(()) };
        if here.standing(wanted) != Standing::Behind {
            return Ok(());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if asked && left.is_zero() {
            return Err(Behind { wanted: wanted.clone(), here });
        }
        if !asked {
            asked = true;
            drop(held);
            let ask = ASK.read().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(ask) = ask {
                ask();
            }
            held = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        held = MOVED.wait_timeout(held, left).unwrap_or_else(PoisonError::into_inner).0;
    }
}

pub fn keep_pins(pins: Arc<dyn Pins>) {
    *PINS.write().unwrap_or_else(PoisonError::into_inner) = Some(pins);
}

pub fn pins() -> Option<Arc<dyn Pins>> {
    PINS.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn started_with(
    pins: &dyn Pins,
    item: &str,
    wait: Duration,
    fresh: impl FnOnce() -> Result<Modules, String>,
) -> Result<Modules, String> {
    if let Some(pin) = pins.pinned(item)? {
        reached(&pin.generation, wait).map_err(|behind| behind.to_string())?;
        return Ok(pin.modules);
    }
    let generation = current().unwrap_or_default();
    let pin = pins.pin(item, &Pin { generation, modules: fresh()? })?;
    reached(&pin.generation, wait).map_err(|behind| behind.to_string())?;
    Ok(pin.modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(packages: u64, edits: i64, print: &str) -> Generation {
        Generation { packages, edits, print: print.into() }
    }

    #[test]
    fn a_server_that_is_behind_waits_for_the_content_and_says_why_when_it_does_not_come() {
        assert_eq!(reached(&at(9, 9, "z"), Duration::ZERO), Ok(()), "content of one machine alone never waits");
        assert_eq!(at(2, 1, "a").standing(&at(2, 1, "a")), Standing::Same);
        assert_eq!(at(2, 1, "a").standing(&at(1, 1, "b")), Standing::Moved);
        assert_eq!(at(2, 1, "a").standing(&at(2, 2, "b")), Standing::Behind);
        loaded(at(1, 1, "a"));
        let behind = reached(&at(2, 1, "b"), Duration::from_millis(10)).expect_err("behind");
        assert!(behind.to_string().contains("try again"), "{behind}");
        asked_by(Arc::new(|| {
            std::thread::spawn(|| loaded(at(2, 1, "b")));
        }));
        assert_eq!(reached(&at(2, 1, "b"), Duration::from_secs(20)), Ok(()));
    }
}
