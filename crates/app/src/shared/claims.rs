use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_engine::sessions::Loss;
use database::{Behind, Claim};
use platform::sync::Locked;

use crate::db::Db;

const STANDS_FOR: i64 = 60_000;
const RENEWED_EVERY: Duration = Duration::from_secs(15);
const CLAIMED_BY_NOBODY: &str = "nobody:";
const WATCHED_EVERY: Duration = Duration::from_millis(500);
const ASKED_AGAIN: Duration = Duration::from_millis(200);
const FORGOTTEN_AFTER: i64 = 24 * 60 * 60 * 1_000;

#[derive(Clone)]
pub(crate) struct Claims(Arc<Inner>);

#[derive(Clone)]
struct Standing {
    claim: Claim,
    since: Instant,
    loss: Loss,
}

struct Inner {
    db: Db,
    server: String,
    stands_for: i64,
    renewed_every: Duration,
    held: Mutex<HashMap<u64, Standing>>,
    next: AtomicU64,
    renewing: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

pub(crate) struct Held {
    pub claim: Claim,
    pub loss: Loss,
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
            server: super::revision(),
            stands_for,
            renewed_every,
            held: Mutex::default(),
            next: AtomicU64::new(0),
            renewing: Mutex::default(),
        }))
    }

    pub(crate) fn server(&self) -> &str {
        &self.0.server
    }

    pub(crate) fn count(&self, prefix: &str) -> usize {
        self.0.held.locked().values().filter(|held| held.claim.name.starts_with(prefix)).count()
    }

    pub(crate) fn take(&self, name: &str) -> Result<Option<Held>, String> {
        let inner = &self.0;
        let holder = format!("{}.{}", inner.server, super::revision());
        let asked = Instant::now();
        let taken = inner.db.write(|conn| Claim::take_in(conn, name, &holder, inner.stands_for));
        let Some(claim) = taken.map_err(|error| error.to_string())? else { return Ok(None) };
        let id = inner.next.fetch_add(1, Ordering::SeqCst);
        let loss = Loss::default();
        inner.held.locked().insert(id, Standing { claim: claim.clone(), since: asked, loss: loss.clone() });
        self.renewing()?;
        Ok(Some(Held { claim, loss, id, claims: self.clone() }))
    }

    pub(crate) fn left(&self, name: &str) -> Result<Option<Held>, String> {
        let mut known = None;
        loop {
            if let Some(held) = self.take(name)? {
                return Ok(Some(held));
            }
            let behind = self.0.db.write(|conn| Claim::behind(conn, name)).map_err(|error| error.to_string())?;
            match behind {
                Behind::Freed => continue,
                Behind::Unknown => return Ok(None),
                Behind::Serving(until) if known.is_some_and(|before| until > before) => return Ok(None),
                Behind::Serving(until) => known = Some(until),
            }
            if self.ours(name) {
                return Ok(None);
            }
            platform::runtime::off_worker(|| std::thread::sleep(ASKED_AGAIN));
        }
    }

    fn ours(&self, name: &str) -> bool {
        self.0.held.locked().values().any(|held| held.claim.name == name)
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
        if !renewing.is_empty() && renewing.iter().all(|thread| !thread.is_finished()) {
            return Ok(());
        }
        let (kept, every) = (Arc::downgrade(&self.0), self.0.renewed_every);
        let renews = std::thread::Builder::new().name("claims".to_owned()).spawn(move || {
            if let Some(inner) = kept.upgrade() {
                inner.forget_old();
            }
            loop {
                std::thread::sleep(every);
                let Some(inner) = kept.upgrade() else { return };
                inner.renew();
            }
        });
        let kept = Arc::downgrade(&self.0);
        let watches = std::thread::Builder::new().name("claims-watch".to_owned()).spawn(move || {
            loop {
                std::thread::sleep(WATCHED_EVERY);
                let Some(inner) = kept.upgrade() else { return };
                inner.lapse();
            }
        });
        *renewing = [renews, watches].into_iter().collect::<Result<_, _>>().map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl Inner {
    fn lost(&self, standing: &Standing) {
        if standing.loss.tell() {
            tracing::warn!(name = standing.claim.name, "a claim of this server lapsed and is no longer its own");
        }
    }

    fn renew(&self) {
        let held: Vec<(u64, Standing)> =
            self.held.locked().iter().map(|(id, standing)| (*id, standing.clone())).collect();
        for (id, standing) in held {
            let asked = Instant::now();
            match standing.claim.renew(self.db.database(), self.stands_for) {
                Ok(true) => {
                    if let Some(standing) = self.held.locked().get_mut(&id) {
                        standing.since = asked;
                    }
                }
                Ok(false) => self.lost(&standing),
                Err(error) => tracing::warn!(%error, name = standing.claim.name, "a claim could not be renewed"),
            }
        }
    }

    fn lapse(&self) {
        let stands = Duration::from_millis(u64::try_from(self.stands_for).unwrap_or(0));
        let lasts = stands - (stands / 10).max((WATCHED_EVERY * 2).min(stands / 3));
        let lapsed: Vec<Standing> =
            self.held.locked().values().filter(|standing| standing.since.elapsed() > lasts).cloned().collect();
        lapsed.iter().for_each(|standing| self.lost(standing));
    }

    fn forget_old(&self) {
        for prefix in [super::SESSION, super::REFRESH] {
            if let Err(error) = Claim::forget(self.db.database(), prefix, FORGOTTEN_AFTER) {
                tracing::debug!(%error, "old claims were not cleared");
            }
        }
    }
}
