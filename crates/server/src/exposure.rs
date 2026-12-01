use std::sync::Arc;
use std::time::{Duration, Instant};

use database::Claim;
use domain::label::{Exposure, Hold, Read, install_exposure};
use store::Store;

use crate::auth::settings::now;
use crate::mcp::SESSIONS;

const CLAIMED: &str = "exposure:";
const LASTS_MS: i64 = 600_000;
const AGAIN: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(120);
const FORGOTTEN_AFTER: i64 = 30 * 86_400;
const CLAIM_IDLE_MS: i64 = 86_400_000;

pub fn share(store: &Arc<Store>) {
    if !store.database().shared() {
        install_exposure(None);
        return;
    }
    crate::browser_logic::share(store);
    install_exposure(Some(Arc::new(StoredExposure(Arc::clone(store)))));
}

#[derive(Debug)]
pub struct StoredExposure(pub Arc<Store>);

fn shown(error: impl std::fmt::Display) -> String {
    error.to_string()
}

struct Held {
    store: Arc<Store>,
    claim: Claim,
}

impl Hold for Held {
    fn stands(&self) -> bool {
        self.store.database().read(|conn| self.claim.stands(conn)).unwrap_or(false)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Err(error) = self.claim.release(self.store.database()) {
            tracing::warn!(%error, "the turn of a session could not be released");
        }
    }
}

impl Exposure for StoredExposure {
    fn open(&self, session: &str) -> Result<(), String> {
        self.0.forget_exposures(SESSIONS, now() - FORGOTTEN_AFTER).map_err(shown)?;
        Claim::forget(self.0.database(), CLAIMED, CLAIM_IDLE_MS).map_err(shown)?;
        self.0.open_exposure(session, now()).map_err(shown)
    }

    fn held(&self, session: &str) -> Result<Option<Vec<Read>>, String> {
        let Some(texts) = self.0.exposure(session).map_err(shown)? else { return Ok(None) };
        let reads = texts.iter().map(|text| serde_json::from_str(text).map_err(shown));
        reads.collect::<Result<_, String>>().map(Some)
    }

    fn keep(&self, session: &str, reads: &[Read]) -> Result<(), String> {
        let texts = reads.iter().map(|read| serde_json::to_string(read).map_err(shown));
        self.0.keep_exposure(session, &texts.collect::<Result<Vec<_>, _>>()?, now()).map_err(shown)
    }

    fn close(&self, session: &str) -> Result<(), String> {
        self.0.close_exposure(session).map_err(shown)
    }

    fn hold(&self, session: &str) -> Result<Box<dyn Hold>, String> {
        let name = format!("{CLAIMED}{session}");
        let holder = uuid::Uuid::new_v4().simple().to_string();
        let began = Instant::now();
        loop {
            if let Some(claim) = Claim::take(self.0.database(), &name, &holder, LASTS_MS).map_err(shown)? {
                return Ok(Box::new(Held { store: Arc::clone(&self.0), claim }));
            }
            if began.elapsed() > LONGEST {
                return Err("another call of this session is still running".to_owned());
            }
            std::thread::sleep(AGAIN);
        }
    }
}

#[cfg(test)]
#[path = "exposure_tests.rs"]
mod tests;
