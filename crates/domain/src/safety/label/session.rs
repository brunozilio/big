use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, RwLock};

use super::{Read, Reads, Trust};

pub const UNKNOWN: &str = "what this session read before, which could not be loaded";

pub trait Hold: Send {
    fn stands(&self) -> bool;
}

pub trait Exposure: Send + Sync {
    fn open(&self, session: &str) -> Result<(), String>;
    fn held(&self, session: &str) -> Result<Option<Vec<Read>>, String>;
    fn keep(&self, session: &str, reads: &[Read]) -> Result<(), String>;
    fn close(&self, session: &str) -> Result<(), String>;
    fn hold(&self, session: &str) -> Result<Box<dyn Hold>, String>;
}

static EXPOSURE: LazyLock<RwLock<Option<Arc<dyn Exposure>>>> = LazyLock::new(RwLock::default);

pub fn install_exposure(exposure: Option<Arc<dyn Exposure>>) {
    *EXPOSURE.write().unwrap_or_else(PoisonError::into_inner) = exposure;
}

pub fn exposure() -> Option<Arc<dyn Exposure>> {
    EXPOSURE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn unknown() -> Read {
    Read::new(UNKNOWN, Trust::External, None).exposed(true, false)
}

pub fn joined(held: &mut Vec<Read>, more: impl IntoIterator<Item = Read>) {
    for read in more {
        if !held.contains(&read) {
            held.push(read);
        }
    }
}

struct Kept {
    session: String,
    exposure: Arc<dyn Exposure>,
    saved: Mutex<Vec<Read>>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Kept").field("session", &self.session).finish_non_exhaustive()
    }
}

impl Kept {
    fn settled(&self, reads: &Mutex<Vec<Read>>) -> Result<(), String> {
        let stored = self.exposure.held(&self.session)?.unwrap_or_default();
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        joined(&mut saved, stored.iter().cloned());
        let unsaved: Vec<Read> = {
            let mut held = locked(reads);
            joined(&mut held, stored);
            held.iter().filter(|read| !saved.contains(read)).cloned().collect()
        };
        if !unsaved.is_empty() {
            self.exposure.keep(&self.session, &unsaved)?;
            joined(&mut saved, unsaved);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SessionReads(pub Reads, Arc<AtomicBool>, Option<Arc<Kept>>);

impl PartialEq for SessionReads {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SessionReads {}

fn locked(reads: &Mutex<Vec<Read>>) -> MutexGuard<'_, Vec<Read>> {
    reads.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SessionReads {
    pub fn of(reads: &[Read]) -> Self {
        Self::over(Arc::new(Mutex::new(reads.to_vec())))
    }

    pub fn over(reads: Reads) -> Self {
        Self(reads, Arc::default(), None)
    }

    pub fn kept(session: &str, exposure: Arc<dyn Exposure>) -> Self {
        let kept = Kept { session: session.to_owned(), exposure, saved: Mutex::default() };
        Self(Reads::default(), Arc::default(), Some(Arc::new(kept)))
    }

    pub fn approve(&self) {
        self.1.store(true, Ordering::SeqCst);
    }

    pub fn approved(&self) -> bool {
        self.1.load(Ordering::SeqCst)
    }

    fn settled(&self) -> bool {
        self.2.as_ref().is_none_or(|kept| kept.settled(&self.0).is_ok())
    }

    pub fn held(&self) -> Vec<Read> {
        let settled = self.settled();
        let mut held = locked(&self.0).clone();
        if !settled {
            held.push(unknown());
        }
        held
    }

    pub fn keep(&self, read: Read) {
        joined(&mut locked(&self.0), [read]);
        self.settled();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    struct Shared {
        down: AtomicBool,
        sessions: Mutex<HashMap<String, Vec<Read>>>,
    }

    impl Shared {
        fn up(&self) -> Result<MutexGuard<'_, HashMap<String, Vec<Read>>>, String> {
            if self.down.load(Ordering::SeqCst) {
                return Err("down".to_owned());
            }
            Ok(self.sessions.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    impl Exposure for Shared {
        fn open(&self, session: &str) -> Result<(), String> {
            self.up()?.entry(session.to_owned()).or_default();
            Ok(())
        }

        fn held(&self, session: &str) -> Result<Option<Vec<Read>>, String> {
            Ok(self.up()?.get(session).cloned())
        }

        fn keep(&self, session: &str, reads: &[Read]) -> Result<(), String> {
            joined(self.up()?.entry(session.to_owned()).or_default(), reads.iter().cloned());
            Ok(())
        }

        fn close(&self, session: &str) -> Result<(), String> {
            self.up()?.remove(session);
            Ok(())
        }

        fn hold(&self, _: &str) -> Result<Box<dyn Hold>, String> {
            Err("not here".to_owned())
        }
    }

    fn issue() -> Read {
        Read::new("issue", Trust::External, None)
    }

    #[test]
    fn what_one_server_read_is_held_by_the_next_one_to_run_the_session() {
        let shared = Arc::new(Shared::default());
        let first = SessionReads::kept("s", Arc::clone(&shared) as Arc<dyn Exposure>);
        let second = SessionReads::kept("s", Arc::clone(&shared) as Arc<dyn Exposure>);
        assert!(second.held().is_empty());
        first.keep(issue());
        assert_eq!(second.held(), [issue()], "seen although it was opened before the read");
        second.keep(Read::new("mail", Trust::External, None));
        assert_eq!(first.held().len(), 2);
        assert!(SessionReads::kept("other", shared).held().is_empty());
    }

    #[test]
    fn a_session_whose_reads_do_not_load_counts_as_one_that_read_anything() {
        let shared = Arc::new(Shared::default());
        shared.down.store(true, Ordering::SeqCst);
        let reads = SessionReads::kept("s", Arc::clone(&shared) as Arc<dyn Exposure>);
        assert_eq!(reads.held(), [unknown()]);
        reads.keep(issue());
        assert_eq!(reads.held(), [issue(), unknown()]);
        shared.down.store(false, Ordering::SeqCst);
        assert_eq!(reads.held(), [issue()], "what it could not save before is saved now");
        assert_eq!(SessionReads::kept("s", shared).held(), [issue()]);
    }
}
