use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use store::fence::{self, Claim};
use store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Servers {
    pub holder: String,
    pub hold: Duration,
    pub renew: Duration,
    pub scan: Duration,
}

fn seconds(text: &str, fallback: u64) -> Duration {
    Duration::from_secs(text.trim().parse().ok().filter(|value| *value > 0).unwrap_or(fallback))
}

impl Servers {
    pub fn configured(store: &Store) -> Servers {
        let hold = seconds(brand::coordination::LEASE_SECONDS.get(), 15).max(Duration::from_secs(3));
        let renew = seconds(brand::coordination::RENEW_SECONDS.get(), 3).min(hold / 3);
        let scan = seconds(brand::coordination::POLL_SECONDS.get(), 1).max(renew);
        Servers { holder: store.node().to_owned(), hold, renew, scan }
    }

    pub fn of(store: &Store) -> Option<Servers> {
        store.shared().then(|| Servers::configured(store))
    }

    pub fn milliseconds(&self) -> i64 {
        i64::try_from(self.hold.as_millis()).unwrap_or(i64::MAX)
    }

    pub fn take(&self, store: &Store, name: &str) -> store::Result<Option<Claim>> {
        store.take_claim(name, &self.holder, self.milliseconds())
    }
}

pub async fn alone<T>(
    store: &Arc<Store>,
    servers: Option<&Servers>,
    subject: &str,
    work: impl Future<Output = T>,
) -> Option<T> {
    let Some(servers) = servers else { return Some(work.await) };
    let (name, taking, taker) = (subject.to_owned(), Arc::clone(store), servers.clone());
    let taken = tokio::task::spawn_blocking(move || taker.take(&taking, &name)).await;
    match taken {
        Ok(Ok(Some(claim))) => Some(fence::within(Some(Arc::new(claim)), work).await),
        Ok(Ok(None)) => None,
        Ok(Err(error)) => {
            tracing::warn!(%error, subject, "the claim could not be asked for");
            None
        }
        Err(error) => {
            tracing::warn!(%error, subject, "the claim could not be asked for");
            None
        }
    }
}
