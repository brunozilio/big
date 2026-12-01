use std::future::Future;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

pub use database::{Claim, Listener};
use database::Conn;

use crate::{Error, Result, Store};

tokio::task_local! {
    static FENCE: Option<Arc<Claim>>;
}

pub fn current() -> Option<Arc<Claim>> {
    FENCE.try_with(Clone::clone).ok().flatten()
}

pub async fn within<F: Future>(claim: Option<Arc<Claim>>, work: F) -> F::Output {
    FENCE.scope(claim, work).await
}

pub fn inside<R>(claim: Option<Arc<Claim>>, work: impl FnOnce() -> R) -> R {
    FENCE.sync_scope(claim, work)
}

impl Store {
    pub fn take_claim(&self, name: &str, holder: &str, milliseconds: i64) -> Result<Option<Claim>> {
        Ok(Claim::take(&self.database, name, holder, milliseconds)?)
    }

    pub fn take_claim_among(
        &self,
        (prefix, most): (&str, usize),
        name: &str,
        holder: &str,
        milliseconds: i64,
    ) -> Result<Option<Claim>> {
        Ok(Claim::take_among(&self.database, (prefix, most), name, holder, milliseconds)?)
    }

    pub fn renew_claims(&self, holder: &str, milliseconds: i64) -> Result<Vec<Claim>> {
        Ok(Claim::renew_all(&self.database, holder, milliseconds)?)
    }

    pub fn release_claim(&self, claim: &Claim) -> Result<()> {
        Ok(claim.release(&self.database)?)
    }

    pub fn live_claims(&self, prefix: &str) -> Result<BTreeSet<String>> {
        let held = Claim::held(&self.database, prefix)?;
        Ok(held.into_iter().filter(|held| held.live).map(|held| held.name).collect())
    }

    pub fn forget_claims(&self, prefix: &str, idle: Duration) -> Result<u64> {
        let idle = i64::try_from(idle.as_millis()).unwrap_or(i64::MAX);
        Ok(Claim::forget(&self.database, prefix, idle)?)
    }

    pub(crate) fn fenced<T: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<T> + Send) -> Result<T> {
        let fence = current();
        self.write(move |conn| {
            if let Some(claim) = &fence
                && !claim.stands(conn)?
            {
                return Err(Error::Lost(claim.name.clone()));
            }
            work(conn)
        })
    }
}
