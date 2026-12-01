use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ::store::Store;
use domain::permission::allowed::{Change, Shelf};
use domain::permission::{Allowed, Clock, Rule};

use super::store::{KEY, Settled, changed, closed, marked, set_problem};

#[derive(Debug, Default)]
struct Seen {
    mark: Option<Option<String>>,
    kept: Allowed,
    fleeting: Vec<Rule>,
    whole: Allowed,
}

impl Seen {
    fn take(&mut self, mark: Option<String>, kept: Allowed) {
        self.whole = Allowed::of(self.fleeting.iter().chain(kept.rules()).cloned());
        self.mark = Some(mark);
        self.kept = kept;
    }
}

pub struct StoredShelf {
    store: Arc<Store>,
    clock: Arc<dyn Clock>,
    seen: Mutex<Seen>,
}

impl std::fmt::Debug for StoredShelf {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("StoredShelf").finish_non_exhaustive()
    }
}

impl StoredShelf {
    pub fn new(store: Arc<Store>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock, seen: Mutex::default() }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> store::Result<Allowed> {
        let mark = self.store.preference_mark(KEY)?;
        {
            let seen = self.seen();
            if seen.mark.as_ref() == Some(&mark) {
                return Ok(seen.whole.clone());
            }
        }
        let (mark, found) = marked(&self.store)?;
        set_problem(found.problem);
        let mut seen = self.seen();
        seen.take(mark, found.allowed);
        Ok(seen.whole.clone())
    }

    fn unconfirmed(&self, error: &store::Error) -> Allowed {
        tracing::warn!(%error, "the allowed list could not be read, so nothing in it is allowed for now");
        let seen = self.seen();
        if seen.mark.is_some() { seen.kept.unconfirmed() } else { closed() }
    }
}

impl Shelf for StoredShelf {
    fn everything(&self) -> Allowed {
        self.read().unwrap_or_else(|error| self.unconfirmed(&error))
    }

    fn change(&self, mended: bool, apply: Change<'_>) -> Option<Allowed> {
        let shared = self.store.database().shared();
        let now = self.clock.now_ms();
        let local = (!shared).then(|| self.seen());
        let fleeting = local.as_ref().map(|seen| seen.fleeting.clone()).unwrap_or_default();
        match changed(&self.store, now, mended, fleeting, apply) {
            Ok(Settled { allowed, kept }) => {
                if let Some((mark, kept)) = kept {
                    let mut seen = local.unwrap_or_else(|| self.seen());
                    seen.fleeting = if shared { Vec::new() } else { allowed.fleeting() };
                    seen.take(mark, kept);
                }
                Some(allowed)
            }
            Err(error) => {
                tracing::warn!(%error, "the allowed list could not be saved");
                None
            }
        }
    }
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
