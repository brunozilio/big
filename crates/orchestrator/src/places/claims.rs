use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use store::fence::Claim;

use super::repository::retry;
use super::spec::Spec;
use super::{ASKED_EVERY, CLAIM, locked, presence};
use crate::agent::{Failure, blocking};
use crate::shared::Shared;

pub fn released(shared: &Shared, claim: &Claim) {
    if let Err(error) = shared.store.release_claim(claim) {
        tracing::warn!(%error, "the claim of a folder could not be released; it lapses by itself");
    }
    shared.places.unclaimed(claim);
}

struct Held {
    shared: Arc<Shared>,
    claim: Option<Claim>,
}

impl Held {
    fn kept(&mut self) {
        self.claim = None;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(claim) = self.claim.take() {
            released(&self.shared, &claim);
        }
    }
}

pub async fn guarded<T, E>(
    shared: &Arc<Shared>,
    claim: &Claim,
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<Result<T, E>, Failure>
where
    T: Send + 'static,
    E: Send + 'static,
{
    let mut held = Held { shared: Arc::clone(shared), claim: Some(claim.clone()) };
    blocking(move || {
        let done = work();
        if done.is_ok() {
            held.kept();
        }
        done
    })
    .await
}

pub async fn claimed(
    shared: &Arc<Shared>,
    spec: &Spec,
    until: tokio::time::Instant,
    given_up: &platform::CancellationToken,
) -> Result<Claim, Failure> {
    let servers = shared.config.servers.clone().ok_or_else(|| retry(spec.name.clone()))?;
    loop {
        let (store, servers, name) = (Arc::clone(&shared.store), servers.clone(), format!("{CLAIM}{}", spec.name));
        let asked = blocking(move || servers.take(&store, &name)).await?;
        match asked {
            Ok(Some(claim)) => {
                shared.places.claimed(&claim);
                return Ok(claim);
            }
            Ok(None) if tokio::time::Instant::now() >= until => {
                return Err(retry(crate::texts::work_busy(spec.language, &spec.name)));
            }
            Ok(None) => tokio::select! {
                () = tokio::time::sleep(ASKED_EVERY) => {}
                () = given_up.cancelled() => return Err(retry(crate::texts::work_busy(spec.language, &spec.name))),
            },
            Err(error) => return Err(retry(error.to_string())),
        }
    }
}

pub fn apart(shared: &Shared, name: &str) -> Option<impl Drop + use<>> {
    struct Apart(Arc<store::Store>, Claim);
    impl Drop for Apart {
        fn drop(&mut self) {
            if let Err(error) = self.0.release_claim(&self.1) {
                tracing::warn!(%error, "the claim of a folder could not be released; it lapses by itself");
            }
        }
    }
    let servers = shared.config.servers.as_ref()?;
    match shared.store.take_claim(&format!("{CLAIM}{name}"), &servers.holder, REMOVING) {
        Ok(claim) => claim.map(|claim| Apart(Arc::clone(&shared.store), claim)),
        Err(error) => {
            tracing::warn!(%error, "who works in a folder could not be asked");
            None
        }
    }
}

const REMOVING: i64 = 600_000;

fn lapsing(shared: &Shared, after: Duration) {
    let claims = locked(&shared.places.claims);
    let mut late = locked(&shared.places.late);
    for (claim, renewed) in claims.values() {
        if renewed.elapsed() >= after && late.insert(claim.name.clone()) {
            tracing::warn!(claim = claim.name, "the claim of a folder could not be renewed in time and is taken as lost");
        }
    }
}

fn renew(shared: &Shared, servers: &sync::Servers) {
    presence::renewed(shared, servers);
    let held: Vec<Claim> = locked(&shared.places.claims).values().map(|(claim, _)| claim.clone()).collect();
    for claim in held {
        let asked = Instant::now();
        match claim.renew(shared.store.database(), servers.milliseconds()) {
            Ok(true) => {
                let mut claims = locked(&shared.places.claims);
                if let Some(known) = claims.get_mut(&claim.name).filter(|(known, _)| *known == claim) {
                    known.1 = asked;
                    locked(&shared.places.late).remove(&claim.name);
                }
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "the claim of a folder could not be renewed"),
        }
    }
}

pub async fn renewing(shared: Weak<Shared>, servers: sync::Servers) {
    let mut going: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        let Some(held) = shared.upgrade() else { return };
        if locked(&held.places.claims).is_empty() && held.token.is_cancelled() && held.places.all_left() {
            let leaving = Arc::clone(&held);
            let _ = tokio::task::spawn_blocking(move || presence::left(&leaving)).await;
            return;
        }
        if going.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
            let (renewer, with) = (Arc::downgrade(&held), servers.clone());
            going = Some(tokio::task::spawn_blocking(move || {
                if let Some(shared) = renewer.upgrade() {
                    renew(&shared, &with);
                }
            }));
        }
        drop(held);
        tokio::time::sleep(servers.renew).await;
        if let Some(held) = shared.upgrade() {
            lapsing(&held, servers.hold.saturating_sub(servers.renew * 2));
        }
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;

    pub async fn broke_while_opening(shared: &Arc<Shared>, spec: &Spec) -> bool {
        let until = tokio::time::Instant::now() + Duration::from_secs(5);
        let given_up = platform::CancellationToken::new();
        let claim = claimed(shared, spec, until, &given_up).await.expect("claimed");
        let broken = guarded::<(), Failure>(shared, &claim, || panic!("broke"));
        broken.await.is_err()
    }
}
