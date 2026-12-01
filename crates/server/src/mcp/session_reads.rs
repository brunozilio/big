use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use domain::label::{Exposure, Hold, Read, exposure, joined};

pub const MOST: usize = 256;
pub const SHARED: &str = "mcp:";

pub use domain::label::Reads;

static SESSIONS: Mutex<Vec<(String, Reads)>> = Mutex::new(Vec::new());

#[derive(Debug, Clone)]
pub enum Session {
    Open(Reads),
    Lost,
    Sessionless,
}

pub fn held(reads: &Reads) -> MutexGuard<'_, Vec<Read>> {
    reads.lock().unwrap_or_else(PoisonError::into_inner)
}

fn all() -> MutexGuard<'static, Vec<(String, Reads)>> {
    SESSIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shared(session: &str) -> String {
    format!("{SHARED}{session}")
}

fn known(session: &str) -> Option<Reads> {
    all().iter().find(|(known, _)| known == session).map(|(_, reads)| Arc::clone(reads))
}

fn here(session: &str) -> Reads {
    let mut kept = all();
    if let Some((_, reads)) = kept.iter().find(|(known, _)| known == session) {
        return Arc::clone(reads);
    }
    let reads = Reads::default();
    kept.push((session.to_owned(), Arc::clone(&reads)));
    let mut over = kept.len().saturating_sub(MOST);
    let in_use = exposure().is_some();
    kept.retain(|(_, reads)| {
        let leaves = over > 0 && !(in_use && Arc::strong_count(reads) > 1);
        over -= usize::from(leaves);
        !leaves
    });
    reads
}

pub fn pinned(session: &str) -> Option<Reads> {
    match find(Some(session)) {
        Session::Open(reads) => exposure().map(|_| reads),
        Session::Lost | Session::Sessionless => None,
    }
}

pub fn open(session: &str) -> Result<(), String> {
    if let Some(exposure) = exposure() {
        exposure.open(&shared(session))?;
    }
    here(session);
    Ok(())
}

pub fn close(session: &str) {
    all().retain(|(known, _)| known != session);
    if let Some(exposure) = exposure()
        && let Err(error) = exposure.close(&shared(session))
    {
        tracing::warn!(%error, "what an MCP session read could not be forgotten");
    }
}

pub fn find(session: Option<&str>) -> Session {
    let Some(session) = session else { return Session::Sessionless };
    match exposure() {
        Some(exposure) => found_in(exposure.as_ref(), session),
        None => known(session).map_or(Session::Lost, Session::Open),
    }
}

fn found_in(exposure: &dyn Exposure, session: &str) -> Session {
    match exposure.held(&shared(session)) {
        Ok(Some(stored)) => {
            let reads = here(session);
            joined(&mut held(&reads), stored);
            Session::Open(reads)
        }
        Ok(None) => {
            all().retain(|(known, _)| known != session);
            Session::Lost
        }
        Err(error) => {
            tracing::warn!(%error, "what an MCP session read could not be loaded");
            Session::Lost
        }
    }
}

pub fn persist(session: &str, pinned: Option<&Reads>) -> Result<(), String> {
    let (Some(exposure), Some(reads)) = (exposure(), pinned) else { return Ok(()) };
    let reads = held(reads).clone();
    kept_in(exposure.as_ref(), session, &reads)
}

fn kept_in(exposure: &dyn Exposure, session: &str, reads: &[Read]) -> Result<(), String> {
    let session = shared(session);
    let Some(stored) = exposure.held(&session)? else { return Ok(()) };
    let fresh: Vec<Read> = reads.iter().filter(|read| !stored.contains(read)).cloned().collect();
    if fresh.is_empty() { Ok(()) } else { exposure.keep(&session, &fresh) }
}

pub struct Turn {
    exposure: Arc<dyn Exposure>,
    session: String,
    hold: Box<dyn Hold>,
}

impl Turn {
    pub fn taken(session: Option<&str>) -> Result<Option<Turn>, String> {
        let (Some(exposure), Some(session)) = (exposure(), session) else { return Ok(None) };
        let hold = exposure.hold(&shared(session))?;
        Ok(Some(Turn { exposure, session: session.to_owned(), hold }))
    }

    pub fn kept(&self, reads: &[Read]) -> Result<bool, String> {
        kept_in(self.exposure.as_ref(), &self.session, reads)?;
        Ok(self.hold.stands())
    }
}

#[cfg(test)]
mod tests {
    use domain::label::Trust;

    use super::*;

    #[test]
    fn a_session_is_known_from_its_opening_until_it_is_closed_or_pushed_out() {
        assert!(matches!(find(None), Session::Sessionless));
        assert!(matches!(find(Some("s-never")), Session::Lost));
        open("s-first").expect("open");
        let Session::Open(reads) = find(Some("s-first")) else { panic!("opened") };
        held(&reads).push(Read::new("Mail", Trust::External, None));
        open("s-first").expect("open");
        let Session::Open(again) = find(Some("s-first")) else { panic!("still open") };
        assert_eq!(held(&again).len(), 1, "opening twice keeps what was read");
        for n in 0..MOST {
            open(&format!("s-{n}")).expect("open");
        }
        assert!(matches!(find(Some("s-first")), Session::Lost), "the oldest leaves first");
        assert!(matches!(find(Some("s-1")), Session::Open(_)));
        close("s-1");
        assert!(matches!(find(Some("s-1")), Session::Lost));
    }
}
