use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use database::Lease;
use store::Store;

static DRAINING: AtomicBool = AtomicBool::new(false);

pub fn enabled() -> Result<bool, String> {
    let enabled = brand::coordination::ENABLED.trim().eq_ignore_ascii_case("true");
    if enabled {
        timing(
            brand::coordination::LEASE_SECONDS.get(),
            brand::coordination::RENEW_SECONDS.get(),
            brand::coordination::POLL_SECONDS.get(),
        )?;
    }
    Ok(enabled)
}

fn timing(lease: &str, renew: &str, poll: &str) -> Result<(), String> {
    let positive =
        |value: &str| value.trim().parse::<u64>().ok().filter(|value| *value > 0 && *value <= i64::MAX as u64);
    let values = positive(lease).zip(positive(renew)).zip(positive(poll));
    match values {
        Some(((lease, renew), _)) if renew < lease => Ok(()),
        _ => Err("coordination intervals must be positive and renew_seconds must be less than lease_seconds".into()),
    }
}

pub fn draining() -> bool {
    DRAINING.load(Ordering::SeqCst)
}

fn seconds(value: &str, fallback: u64) -> u64 {
    value.trim().parse().ok().filter(|value| *value > 0).unwrap_or(fallback)
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

pub fn lease() -> Lease {
    let holder = format!("{}-{}", std::process::id(), jiff::Timestamp::now().as_nanosecond());
    Lease::new(brand::coordination::NAME.get(), holder, seconds(brand::coordination::LEASE_SECONDS.get(), 15) as i64)
}

pub async fn take_turn(store: &Arc<Store>, lease: &Lease) {
    let mut told = false;
    loop {
        let (store, mine) = (Arc::clone(store), lease.clone());
        let turn = tokio::task::spawn_blocking(move || mine.take(store.database(), now())).await;
        match turn {
            Ok(Ok(turn)) if turn.held => return,
            Ok(Err(error)) => tracing::warn!(%error, "the turn could not be asked for"),
            _ => {}
        }
        if !told {
            tracing::info!("waiting for the running server to hand over its turn");
            told = true;
        }
        tokio::time::sleep(Duration::from_secs(seconds(brand::coordination::POLL_SECONDS.get(), 1))).await;
    }
}

pub fn keep_turn(store: Arc<Store>, lease: Lease, step_down: impl FnOnce() + Send + 'static) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(seconds(brand::coordination::RENEW_SECONDS.get(), 3))).await;
            let (held, mine) = (Arc::clone(&store), lease.clone());
            let turn = tokio::task::spawn_blocking(move || mine.take(held.database(), now())).await;
            let leave = match turn {
                Ok(Ok(turn)) => !turn.held || turn.wanted,
                _ => false,
            };
            if leave {
                tracing::info!("another server asked for the turn; this one stops its work and drains");
                DRAINING.store(true, Ordering::SeqCst);
                step_down();
                let mine = lease.clone();
                let _ = tokio::task::spawn_blocking(move || mine.release(store.database())).await;
                return;
            }
        }
    });
}

pub fn release(store: &Store, lease: &Lease) {
    if let Err(error) = lease.release(store.database()) {
        tracing::warn!(%error, "the turn could not be released");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_timing_rejects_expired_or_invalid_renewal_intervals() {
        assert!(timing("15", "3", "1").is_ok());
        for values in [("3", "3", "1"), ("0", "1", "1"), ("15", "0", "1"), ("15", "3", "0"), ("bad", "3", "1")] {
            assert!(timing(values.0, values.1, values.2).is_err());
        }
    }

    #[tokio::test]
    async fn coordination_hands_over_a_local_database_without_cloud_services() {
        let store = Arc::new(Store::in_memory(0).expect("store"));
        let first = Lease::new("test", "first", 15);
        let second = Lease::new("test", "second", 15);
        take_turn(&store, &first).await;
        assert!(!second.take(store.database(), now()).expect("ask").held);
        assert!(first.take(store.database(), now()).expect("renew").wanted);
        release(&store, &first);
        take_turn(&store, &second).await;
        assert!(second.take(store.database(), now()).expect("renew").held);
        release(&store, &second);
    }
}
