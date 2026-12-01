use std::sync::Arc;
use std::time::{Duration, Instant};

use connectors::ActionError;
use serde_json::Value;
use store::Store;
use store::fence::Claim;

use super::backoff::Pace;
use super::event::event_of;
use super::sink::Sink;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Delivered { through: u64, acked: usize, rejected: usize },
    Idle,
    Elsewhere,
    Failed { wait: Duration },
}

const CLAIMED: &str = "audit/";
const STANDS_FOR: Duration = Duration::from_secs(15);
const RENEWED_EVERY: Duration = Duration::from_secs(4);
const ASKED_AGAIN: Duration = Duration::from_secs(2);
const TRIES_HERE: u32 = 5;

#[derive(Debug)]
pub struct Outbox {
    store: Arc<Store>,
    sink: Arc<dyn Sink>,
    pace: Pace,
    failures: u32,
}

impl Outbox {
    pub fn new(store: Arc<Store>, sink: Arc<dyn Sink>, pace: Pace) -> Outbox {
        Outbox { store, sink, pace, failures: 0 }
    }

    async fn asked<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Store) -> store::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let store = Arc::clone(&self.store);
        let asked = tokio::task::spawn_blocking(move || ask(&store)).await.map_err(|error| error.to_string())?;
        asked.map_err(|error| error.to_string())
    }

    fn stands_for() -> i64 {
        i64::try_from(STANDS_FOR.as_millis()).unwrap_or(i64::MAX)
    }

    async fn renewed(&self, claim: &Claim) -> Result<bool, String> {
        let claim = claim.clone();
        self.asked(move |store| Ok(claim.renew(store.database(), Self::stands_for())?)).await
    }

    async fn passed_on(&self, claim: Claim) {
        if let Err(error) = self.asked(move |store| store.release_claim(&claim)).await {
            tracing::debug!(error, "the claim on an audit sink lapses by itself");
        }
    }

    async fn lost(&self, claim: &Claim) {
        let mut stood = Instant::now();
        loop {
            tokio::time::sleep(RENEWED_EVERY).await;
            let asked = Instant::now();
            match tokio::time::timeout(RENEWED_EVERY, self.renewed(claim)).await {
                Ok(Ok(true)) => stood = asked,
                Ok(Ok(false)) => return,
                _ if stood.elapsed() + RENEWED_EVERY >= STANDS_FOR => return,
                _ => {}
            }
        }
    }

    pub async fn step(&mut self) -> Step {
        if !self.store.shared() {
            return self.sent().await;
        }
        let (name, node) = (format!("{CLAIMED}{}", self.sink.name()), self.store.node().to_owned());
        let taken = self.asked(move |store| store.take_claim(&name, &node, Self::stands_for())).await;
        let claim = match taken {
            Ok(Some(claim)) => claim,
            Ok(None) => return Step::Elsewhere,
            Err(error) => return self.failed(&error, None).await,
        };
        let watched = Outbox { store: Arc::clone(&self.store), sink: Arc::clone(&self.sink), pace: self.pace, failures: 0 };
        tokio::select! {
            step = self.sent() => {
                if matches!(step, Step::Failed { .. }) && self.failures.is_multiple_of(TRIES_HERE) {
                    self.passed_on(claim).await;
                }
                step
            }
            () = watched.lost(&claim) => {
                tracing::warn!(sink = self.sink.name(), "another server delivers these audit events now");
                Step::Elsewhere
            }
        }
    }

    async fn sent(&mut self) -> Step {
        let name = self.sink.name().to_owned();
        let (offered, most) = (name.clone(), self.pace.offer);
        let (delivery, pending) = match self.asked(move |store| store.audit_outbox(&offered, most)).await {
            Ok(found) => found,
            Err(error) => return self.failed(&error, None).await,
        };
        let (Some(first), Some(last)) = (pending.first(), pending.last()) else { return Step::Idle };
        let events: Result<Vec<Value>, ActionError> = pending.iter().map(event_of).collect();
        let events = match events {
            Ok(events) => events,
            Err(error) => return self.failed(&error.message, None).await,
        };
        let key = format!("audit:{name}:{}-{}", first.seq, last.seq);
        let ack = match self.sink.deliver(&events, &key).await {
            Ok(ack) if ack.taken() > 0 => ack,
            Ok(_) => return self.failed("the sink took no event", None).await,
            Err(error) => return self.failed(&error.message, self.pace.rate_limited(&error.class)).await,
        };
        let Some(taken) = pending.get(ack.taken() - 1) else {
            return self.failed("the sink took more than offered", None).await;
        };
        let through = taken.seq;
        let dropped = u64::try_from(ack.rejected).unwrap_or(u64::MAX);
        let (sink, from) = (name.clone(), delivery.delivered);
        match self.asked(move |store| store.audit_delivered(&sink, from, through, dropped)).await {
            Ok(true) => {
                self.failures = 0;
                if ack.rejected > 0 {
                    tracing::warn!(sink = name, rejected = ack.rejected, through, "the sink rejected audit events");
                }
                Step::Delivered { through, acked: ack.ack, rejected: ack.rejected }
            }
            Ok(false) => Step::Idle,
            Err(error) => self.failed(&error, None).await,
        }
    }

    async fn failed(&mut self, why: &str, at_least: Option<Duration>) -> Step {
        self.failures = self.failures.saturating_add(1);
        let name = self.sink.name();
        let (sink, because) = (name.to_owned(), why.to_owned());
        if let Err(error) = self.asked(move |store| store.audit_undelivered(&sink, &because)).await {
            tracing::warn!(sink = name, error, "the audit delivery failure could not be recorded");
        }
        let wait = self.pace.backoff(self.failures).max(at_least.unwrap_or_default());
        tracing::warn!(
            sink = name,
            why,
            attempts = self.failures,
            wait_ms = wait.as_millis(),
            "audit events wait for the sink"
        );
        Step::Failed { wait }
    }

    pub async fn run(mut self) {
        loop {
            match self.step().await {
                Step::Delivered { .. } => tokio::task::yield_now().await,
                Step::Idle => tokio::time::sleep(self.pace.idle).await,
                Step::Elsewhere => tokio::time::sleep(self.pace.idle.max(ASKED_AGAIN)).await,
                Step::Failed { wait } => tokio::time::sleep(wait).await,
            }
        }
    }
}
