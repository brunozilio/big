use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::wire::Wire;
use crate::{Error, Result};

struct Held {
    idle: Vec<(Wire, Instant)>,
    open: usize,
    most: usize,
}

pub struct Pool {
    held: Mutex<Held>,
    freed: Condvar,
    wait: Duration,
    check: Duration,
}

pub struct Slot<'a> {
    pool: &'a Pool,
    client: Option<(Wire, Instant)>,
}

impl Pool {
    pub fn new(most: usize, wait: Duration, check: Duration) -> Self {
        let held = Mutex::new(Held { idle: Vec::new(), open: 0, most: most.max(1) });
        Self { held, freed: Condvar::new(), wait, check }
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn limit(&self, most: usize) {
        self.held().most = most.max(1);
    }

    pub fn most(&self) -> usize {
        self.held().most
    }

    pub fn take(&self) -> Result<Slot<'_>> {
        let deadline = Instant::now() + self.wait;
        let mut held = self.held();
        loop {
            if let Some(client) = held.idle.pop() {
                return Ok(Slot { pool: self, client: Some(client) });
            }
            if held.open < held.most {
                held.open += 1;
                return Ok(Slot { pool: self, client: None });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Setup("every database connection is busy".to_owned()));
            }
            held = self.freed.wait_timeout(held, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    pub fn discard_idle(&self) {
        let mut held = self.held();
        let idle = std::mem::take(&mut held.idle);
        held.open = held.open.saturating_sub(idle.len());
        drop(held);
        if !idle.is_empty() {
            self.freed.notify_all();
        }
    }
}

impl Slot<'_> {
    pub fn ready(&mut self, open: impl FnOnce() -> Result<Wire>) -> Result<&mut Wire> {
        let rested = self.pool.check;
        if self.client.as_mut().is_some_and(|(wire, since)| wire.is_closed() || (since.elapsed() >= rested && !wire.alive())) {
            self.client = None;
            self.pool.discard_idle();
        }
        if self.client.is_none() {
            self.client = Some((open()?, Instant::now()));
        }
        self.client.as_mut().map(|(wire, _)| wire).ok_or_else(|| Error::Setup("no database connection".to_owned()))
    }

    pub fn keep(mut self) {
        let Some((wire, _)) = self.client.take() else { return };
        self.pool.held().idle.push((wire, Instant::now()));
        self.pool.freed.notify_one();
        std::mem::forget(self);
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.client = None;
        let mut held = self.pool.held();
        held.open = held.open.saturating_sub(1);
        drop(held);
        self.pool.freed.notify_one();
    }
}
