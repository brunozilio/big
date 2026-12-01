use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use database::Claim;
use platform::sync::Locked;

use crate::db::Db;

const STANDS_FOR: i64 = 60_000;
const RENEWED_EVERY: Duration = Duration::from_secs(15);
const CLAIMED_BY_NOBODY: &str = "nobody:";
const ASKED_AGAIN: Duration = Duration::from_millis(200);
const FORGOTTEN_AFTER: i64 = 24 * 60 * 60 * 1_000;

#[derive(Clone)]
pub(crate) struct Claims(Arc<Inner>);

struct Inner {
    db: Db,
    stands_for: i64,
    renewed_every: Duration,
    held: Mutex<HashMap<u64, (Claim, Arc<AtomicBool>)>>,
    next: AtomicU64,
    renewing: Mutex<Option<std::thread::JoinHandle<()>>>,
}

pub(crate) struct Held {
    pub claim: Claim,
    id: u64,
    claims: Claims,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.claims.0.held.locked().remove(&self.id);
        let released = platform::runtime::off_worker(|| self.claim.release(self.claims.0.db.database()));
        if let Err(error) = released {
            tracing::warn!(%error, name = self.claim.name, "a claim was not given back; it lapses by itself");
        }
    }
}

impl Claims {
    pub(crate) fn on(db: Db) -> Self {
        if let Err(error) = Claim::held(db.database(), CLAIMED_BY_NOBODY) {
            tracing::warn!(%error, "the claims of every server could not be read");
        }
        Self::lasting(db, STANDS_FOR, RENEWED_EVERY)
    }

    pub(crate) fn lasting(db: Db, stands_for: i64, renewed_every: Duration) -> Self {
        Self(Arc::new(Inner {
            db,
            stands_for,
            renewed_every,
            held: Mutex::default(),
            next: AtomicU64::new(0),
            renewing: Mutex::new(None),
        }))
    }

    pub(crate) fn take(&self, name: &str) -> Result<Option<Held>, String> {
        let inner = &self.0;
        let holder = super::revision();
        let taken = inner.db.write(|conn| Claim::take_in(conn, name, &holder, inner.stands_for));
        let Some(claim) = taken.map_err(|error| error.to_string())? else { return Ok(None) };
        let id = inner.next.fetch_add(1, Ordering::SeqCst);
        inner.held.locked().insert(id, (claim.clone(), Arc::default()));
        self.renewing()?;
        Ok(Some(Held { claim, id, claims: self.clone() }))
    }

    pub(crate) fn within(&self, name: &str, wait: Duration) -> Result<Option<Held>, String> {
        let give_up = Instant::now() + wait;
        loop {
            if let Some(held) = self.take(name)? {
                return Ok(Some(held));
            }
            if Instant::now() >= give_up {
                return Ok(None);
            }
            platform::runtime::off_worker(|| std::thread::sleep(ASKED_AGAIN));
        }
    }

    fn renewing(&self) -> Result<(), String> {
        let mut renewing = self.0.renewing.locked();
        if renewing.as_ref().is_some_and(|thread| !thread.is_finished()) {
            return Ok(());
        }
        let kept = Arc::downgrade(&self.0);
        let every = self.0.renewed_every;
        let started = std::thread::Builder::new().name("claims".to_owned()).spawn(move || {
            if let Some(inner) = kept.upgrade() {
                inner.forget_old();
            }
            loop {
                std::thread::sleep(every);
                let Some(inner) = kept.upgrade() else { return };
                inner.renew();
            }
        });
        *renewing = Some(started.map_err(|error| error.to_string())?);
        Ok(())
    }
}

impl Inner {
    fn renew(&self) {
        let held: Vec<(Claim, Arc<AtomicBool>)> = self.held.locked().values().cloned().collect();
        for (claim, lost) in held {
            match claim.renew(self.db.database(), self.stands_for) {
                Ok(true) => {}
                Ok(false) => {
                    if !lost.swap(true, Ordering::SeqCst) {
                        tracing::warn!(name = claim.name, "a claim of this server lapsed and is no longer its own");
                    }
                }
                Err(error) => tracing::warn!(%error, name = claim.name, "a claim could not be renewed"),
            }
        }
    }

    fn forget_old(&self) {
        for prefix in [super::SESSION, super::REFRESH] {
            if let Err(error) = Claim::forget(self.db.database(), prefix, FORGOTTEN_AFTER) {
                tracing::debug!(%error, "old claims were not cleared");
            }
        }
    }
}
