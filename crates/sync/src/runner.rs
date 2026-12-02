use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use connectors::{Connectors, ExternalEvent};
use domain::breaker::{Breaker, Trip};
use domain::connection::{Capability, ConnectionId};
use domain::effect::{ErrorClass, next_retry};
use domain::workflow::{Observed, WorkflowEvent};
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use store::Store;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::book::{Book, Entry};
use crate::config::SyncConfig;
use crate::desired::Desired;
use crate::error::Error;
use crate::health::Health;
use crate::servers::{Servers, alone};
use crate::sink::EventSink;
use crate::view::ItemView;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PollReport {
    pub fetched: usize,
    pub duplicates: usize,
    pub delivered: usize,
    pub triggered: usize,
    pub observed: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub items: usize,
    pub corrections: usize,
    pub overtaken: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Default)]
pub struct TickReport {
    pub polled: Vec<(ConnectionId, Result<Option<PollReport>, String>)>,
    pub reconciled: Option<ReconcileReport>,
}

#[derive(Debug, Default)]
struct Schedule {
    due: HashMap<ConnectionId, Instant>,
    reconcile_at: Option<Instant>,
    parked: HashMap<ConnectionId, Entry>,
}

#[derive(Debug)]
pub struct Synchronizer {
    pub(crate) store: Arc<Store>,
    pub(crate) connectors: Arc<Connectors>,
    pub(crate) sink: Arc<dyn EventSink>,
    view: Arc<dyn ItemView>,
    pub(crate) health: Arc<Health>,
    pub(crate) circuits: Arc<Mutex<Breaker>>,
    config: SyncConfig,
    servers: Option<Servers>,
    schedule: Mutex<Schedule>,
    wake: Notify,
    stopped: AtomicBool,
}

pub(crate) fn observed(event: &ExternalEvent) -> Observed {
    Observed {
        id: event.id.clone(),
        connection: event.connection.to_string(),
        kind: event.kind.clone(),
        subject: event.subject.clone(),
        data: event.data.clone(),
        at: event.at.as_millisecond(),
        aliases: event.aliases.clone(),
        capability: event.capability.to_string(),
    }
}

pub(crate) fn reconciled(field: &str, local: Value, remote: Value, action: &str) -> WorkflowEvent {
    WorkflowEvent::Reconciled { field: field.to_owned(), local, remote, action: action.to_owned() }
}

fn moved(outcome: &Result<Option<PollReport>, String>) -> bool {
    match outcome {
        Ok(Some(report)) => report.delivered + report.triggered + report.observed > 0,
        Ok(None) => false,
        Err(_) => true,
    }
}

pub(crate) fn linked(desired: &Desired, book: &Book) -> BTreeSet<ConnectionId> {
    let mut found = BTreeSet::new();
    for reference in &desired.references {
        for (read, _) in crate::reconcile::reads(desired, reference) {
            if let Some(entry) = book.resolve_for(&desired.owner, reference.connection.as_deref(), read.capability()) {
                found.insert(entry.connection.id.clone());
            }
        }
        if let Some(entry) = reference.connection.as_deref().and_then(|id| book.find(id)) {
            found.insert(entry.connection.id.clone());
        }
    }
    found
}

impl Synchronizer {
    pub fn new(
        store: Arc<Store>,
        connectors: Arc<Connectors>,
        sink: Arc<dyn EventSink>,
        view: Arc<dyn ItemView>,
        circuits: Arc<Mutex<Breaker>>,
        config: SyncConfig,
    ) -> Synchronizer {
        Synchronizer {
            store,
            connectors,
            sink,
            view,
            health: Arc::new(Health::new()),
            circuits,
            config,
            servers: None,
            schedule: Mutex::default(),
            wake: Notify::new(),
            stopped: AtomicBool::new(false),
        }
    }

    #[must_use]
    pub fn among(mut self, servers: Option<Servers>) -> Synchronizer {
        self.servers = servers;
        self
    }

    fn elsewhere(&self, every: Duration) -> Duration {
        self.servers.as_ref().map_or(every, |servers| every.min(servers.hold * 2))
    }

    pub fn health(&self) -> &Arc<Health> {
        &self.health
    }

    pub fn connectors(&self) -> &Arc<Connectors> {
        &self.connectors
    }

    pub fn config(&self) -> &SyncConfig {
        &self.config
    }

    pub fn circuits(&self) -> &Arc<Mutex<Breaker>> {
        &self.circuits
    }

    fn schedule(&self) -> std::sync::MutexGuard<'_, Schedule> {
        self.schedule.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn hurry(&self) {
        let mut schedule = self.schedule();
        schedule.due.clear();
        drop(schedule);
        self.wake.notify_one();
    }

    pub fn reconcile_soon(&self) {
        self.schedule().reconcile_at = None;
        self.wake.notify_one();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub(crate) async fn active(&self) -> Result<Vec<Desired>, Error> {
        self.view.active().await
    }

    pub fn due(&self, connection: &ConnectionId) -> Option<Instant> {
        self.schedule().due.get(connection).copied()
    }

    pub async fn run(&self) {
        while !self.stopped.load(Ordering::SeqCst) {
            let wake = match self.tick().await {
                Ok((_, next)) => next,
                Err(_) => Instant::now() + self.config.retry.initial,
            };
            let _ = tokio::time::timeout_at(wake, self.wake.notified()).await;
        }
    }

    pub async fn tick(&self) -> Result<(TickReport, Instant), Error> {
        let book = crate::stored::stored(&self.store, Book::load).await?;
        let mut desired = self.view.active().await?;
        let mut report = TickReport { polled: self.poll_due(&book, &desired).await, reconciled: None };
        if self.schedule().reconcile_at.is_none_or(|at| at <= Instant::now()) {
            if report.polled.iter().any(|(_, outcome)| moved(outcome)) {
                desired = self.view.active().await?;
            }
            let work = self.reconcile_and_prune(&book, &desired);
            let done = alone(&self.store, self.servers.as_ref(), "sync/reconcile", work).await.transpose()?;
            let every = match &done {
                Some(done) if done.overtaken > 0 => self.config.fast_poll,
                Some(_) => self.config.reconcile_every,
                None => self.elsewhere(self.config.reconcile_every),
            };
            report.reconciled = done;
            self.schedule().reconcile_at = Some(Instant::now() + every);
        }
        Ok((report, self.next_wake(&book)))
    }

    async fn reconcile_and_prune(&self, book: &Book, desired: &[Desired]) -> Result<ReconcileReport, Error> {
        let done = self.reconcile_with(book, desired).await;
        self.keep_the_store_small().await?;
        Ok(done)
    }

    async fn poll_due(
        &self,
        book: &Book,
        desired: &[Desired],
    ) -> Vec<(ConnectionId, Result<Option<PollReport>, String>)> {
        let now = Instant::now();
        let due: Vec<&Entry> = book
            .entries
            .iter()
            .filter(|entry| !self.parked(entry) && !self.due(&entry.connection.id).is_some_and(|due| due > now))
            .collect();
        let polls: Vec<_> = due.into_iter().map(|entry| self.poll_scheduled(entry, book, desired)).collect();
        stream::iter(polls).buffered(self.config.concurrency).collect().await
    }

    async fn poll_scheduled(
        &self,
        entry: &Entry,
        book: &Book,
        desired: &[Desired],
    ) -> (ConnectionId, Result<Option<PollReport>, String>) {
        let subject = format!("sync/connection/{}", entry.connection.id);
        let polling = self.poll_entry(entry, book, desired);
        let polled = alone(&self.store, self.servers.as_ref(), &subject, polling).await;
        let (outcome, delay) = polled.unwrap_or_else(|| (Ok(None), self.elsewhere(self.interval(entry, desired))));
        self.schedule().due.insert(entry.connection.id.clone(), Instant::now() + delay);
        (entry.connection.id.clone(), outcome)
    }

    async fn keep_the_store_small(&self) -> Result<(), Error> {
        let (seen, ended) = (self.config.seen_retention, self.config.ended_retention);
        let forgotten = crate::stored::stored(&self.store, move |store| {
            store.prune_seen(seen)?;
            store.prune_kept_events(seen)?;
            store.forget_messages(Duration::ZERO)?;
            store.forget_ended(ended)
        })
        .await?;
        if forgotten.items > 0 {
            tracing::info!(items = forgotten.items, "items ended long ago were forgotten");
        }
        Ok(())
    }

    fn parked(&self, entry: &Entry) -> bool {
        let mut schedule = self.schedule();
        match schedule.parked.get(&entry.connection.id) {
            Some(parked) if parked == entry => true,
            Some(_) => {
                schedule.parked.remove(&entry.connection.id);
                let poll_key = format!("poll:{}", entry.connection.id.as_str());
                self.circuits.lock().unwrap_or_else(PoisonError::into_inner).success(&poll_key);
                false
            }
            None => false,
        }
    }

    pub fn is_parked(&self, connection: &ConnectionId) -> bool {
        self.schedule().parked.contains_key(connection)
    }

    fn next_wake(&self, book: &Book) -> Instant {
        let now = Instant::now();
        let schedule = self.schedule();
        let polling = book.entries.iter().filter(|entry| schedule.parked.get(&entry.connection.id) != Some(*entry));
        let polls = polling.map(|entry| schedule.due.get(&entry.connection.id).copied().unwrap_or(now));
        polls.chain(schedule.reconcile_at).min().unwrap_or(now + self.config.slow_poll)
    }

    pub(crate) fn interval(&self, entry: &Entry, desired: &[Desired]) -> Duration {
        if desired.iter().any(|item| item.waits_on(&entry.connection)) {
            self.config.fast_poll
        } else {
            self.config.slow_poll
        }
    }

    async fn poll_entry(
        &self,
        entry: &Entry,
        book: &Book,
        desired: &[Desired],
    ) -> (Result<Option<PollReport>, String>, Duration) {
        let id = &entry.connection.id;
        let poll_key = format!("poll:{}", id.as_str());
        if !self.circuits.lock().unwrap_or_else(PoisonError::into_inner).allow(&poll_key, crate::clock::now_ms()) {
            return (Ok(None), self.config().slow_poll);
        }
        if let Some(wait) = self.connectors.limiter().waiting(id) {
            return (Ok(None), wait);
        }
        match self.poll_connection(entry, desired).await {
            Ok(report) => {
                if report.is_some() {
                    self.health.healthy(id);
                    self.circuits.lock().unwrap_or_else(PoisonError::into_inner).success(&poll_key);
                }
                (Ok(report), self.interval(entry, desired))
            }
            Err(error) => {
                let delay = self.after_failure(entry, book, desired, &error).await;
                (Err(error.to_string()), delay)
            }
        }
    }

    async fn after_failure(&self, entry: &Entry, book: &Book, desired: &[Desired], error: &Error) -> Duration {
        let id = &entry.connection.id;
        let class = error.class();
        if class == ErrorClass::Permanent {
            tracing::warn!(
                connection = %id.as_str(),
                %error,
                "the sync of a connection failed for good; it waits until the connection or its settings change"
            );
            self.health.failing(id, &error.to_string());
            self.schedule().parked.insert(id.clone(), entry.clone());
            let poll_key = format!("poll:{}", id.as_str());
            let cool = u64::try_from(self.config().slow_poll.as_millis()).unwrap_or(u64::MAX);
            self.circuits.lock().unwrap_or_else(PoisonError::into_inner).fail(
                &poll_key,
                crate::clock::now_ms(),
                Trip::Permanent,
                cool,
            );
            return self.config.slow_poll;
        }
        tracing::warn!(connection = %id.as_str(), ?class, %error, "the sync of a connection failed");
        if class == ErrorClass::Auth {
            let _ = self.revoke(id, &error.to_string(), book, desired).await;
            return self.config.slow_poll;
        }
        let attempt = self.health.failing(id, &error.to_string());
        let delay = next_retry(&self.config.retry, attempt, &class).unwrap_or(self.config.slow_poll);
        let held = self.connectors.limiter().waiting(id).unwrap_or_default();
        delay.max(held).max(self.config.retry.initial.min(self.config.fast_poll))
    }

    pub(crate) async fn revoke(
        &self,
        id: &ConnectionId,
        reason: &str,
        book: &Book,
        desired: &[Desired],
    ) -> Result<(), Error> {
        if !self.health.revoked(id, reason) {
            return Ok(());
        }
        for item in desired.iter().filter(|item| linked(item, book).contains(id)) {
            let event = reconciled("connection", json!(id), json!("revoked"), "reconnect");
            self.sink.record(&item.item, &[event]).await?;
        }
        Ok(())
    }

    pub(crate) fn synthetic(
        entry: &Entry,
        capability: &str,
        kind: &str,
        subject: &str,
        data: Value,
        id: String,
    ) -> ExternalEvent {
        ExternalEvent {
            id,
            connection: entry.connection.id.clone(),
            capability: Capability::from(capability),
            kind: kind.to_owned(),
            subject: subject.to_owned(),
            data,
            at: jiff::Timestamp::now(),
            scope: String::new(),
            aliases: Vec::new(),
        }
    }
}
