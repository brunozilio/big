use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use postgres::Client;

use crate::{Error, Result};

const WAIT: Duration = Duration::from_secs(30);

struct Held {
    idle: Vec<Client>,
    open: usize,
    most: usize,
}

pub struct Pool {
    held: Mutex<Held>,
    freed: Condvar,
}

pub struct Slot<'a> {
    pool: &'a Pool,
    client: Option<Client>,
}

impl Pool {
    pub fn new(most: usize) -> Self {
        Self { held: Mutex::new(Held { idle: Vec::new(), open: 0, most: most.max(1) }), freed: Condvar::new() }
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
        let deadline = Instant::now() + WAIT;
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

    pub fn drain(&self) -> Vec<Client> {
        std::mem::take(&mut self.held().idle)
    }
}

impl Slot<'_> {
    pub fn ready(&mut self, open: impl FnOnce() -> Result<Client>) -> Result<&mut Client> {
        if self.client.as_ref().is_none_or(Client::is_closed) {
            self.client = None;
            self.client = Some(open()?);
        }
        self.client.as_mut().ok_or_else(|| Error::Setup("no database connection".to_owned()))
    }

    pub fn keep(mut self) {
        let Some(client) = self.client.take() else { return };
        self.pool.held().idle.push(client);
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
