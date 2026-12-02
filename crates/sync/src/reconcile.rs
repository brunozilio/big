use connectors::{Condition, ExternalEvent, Replaced};
use domain::effect::{Effect, ErrorClass};
use domain::workflow::{Reference, WorkItem, WorkflowEvent};
use futures_util::stream::{self, StreamExt};
use serde_json::{Map, Value, json};

use crate::book::{Book, Entry};
use crate::desired::{Desired, desired_of};
use crate::error::Error;
use crate::policy::{Call, DeclaredField, FieldPolicy, Local};
use crate::runner::{ReconcileReport, Synchronizer, observed, reconciled};
use crate::sink::Announced;
use domain::breaker::Trip;
use std::sync::PoisonError;

const TRIGGERED: domain::origin::Attribution =
    domain::origin::Attribution { item: None, step: None, origin: domain::origin::Origin::Trigger };

pub(crate) struct Divergence {
    pub(crate) field: String,
    pub(crate) policy: FieldPolicy,
    pub(crate) local: Value,
    pub(crate) remote: Value,
    pub(crate) event: ExternalEvent,
    pub(crate) reapply: Option<(String, Value)>,
    pub(crate) adopt: Vec<WorkflowEvent>,
}

const TRIES: usize = 3;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

fn reconcile_key(item: &str, field: &str, subject: &str) -> String {
    format!("sync:{item}:{field}:{subject}")
}

fn reference_key(item: &str, subject: &str) -> String {
    format!("sync:item:{item}:{subject}")
}

#[derive(Debug, Clone, Copy, Default)]
struct Settled {
    corrections: usize,
    overtaken: usize,
}

impl Settled {
    fn corrected() -> Settled {
        Settled { corrections: 1, overtaken: 0 }
    }

    fn overtaken() -> Settled {
        Settled { corrections: 0, overtaken: 1 }
    }

    fn add(&mut self, other: Settled) {
        self.corrections += other.corrections;
        self.overtaken += other.overtaken;
    }
}

struct Apart<'a> {
    entry: &'a Entry,
    item: &'a Desired,
    reference: &'a Reference,
    field: &'a DeclaredField,
    read: (&'a str, &'a Value),
    divergence: Divergence,
}

impl Apart<'_> {
    fn told(&self, action: &str) -> WorkflowEvent {
        let divergence = &self.divergence;
        reconciled(&divergence.field, divergence.local.clone(), divergence.remote.clone(), action)
    }
}

type Fields<'a> = Vec<(&'a str, &'a DeclaredField)>;

fn pushing(item: &WorkItem, kept: &Local, divergence: &Divergence) -> bool {
    item.effects.values().filter(|entry| entry.outcome.is_none()).any(|entry| match &entry.request.effect {
        Effect::StatusSet { .. } => *kept == Local::Status,
        Effect::ImpedimentSet { .. } => *kept == Local::Impediment,
        Effect::ConnectorCall(call) => divergence.reapply.as_ref().is_some_and(|(action, _)| action == &call.action),
        _ => false,
    })
}

fn kept_same(item: &Desired, fresh: &Desired, reference: &Reference, name: &str, kept: &Local) -> bool {
    let known =
        fresh.references.iter().find(|known| known.kind == reference.kind && known.subject == reference.subject);
    known.is_some_and(|known| {
        !known.done
            && known.connection == reference.connection
            && local_of(item, reference, name, kept) == local_of(fresh, known, name, kept)
    })
}

fn agrees(local: &Value, remote: &Value) -> bool {
    match (local.as_str(), remote.as_str()) {
        (Some(local), Some(remote)) => local.trim().to_lowercase() == remote.trim().to_lowercase(),
        _ => local == remote,
    }
}

pub(crate) fn vars(item: &Desired, reference: &Reference, local: &Value, field: &str) -> Map<String, Value> {
    let reason = item.impediment.as_ref().and_then(|impediment| impediment.reason.clone());
    let mut vars = Map::new();
    vars.insert("subject".into(), json!(reference.subject));
    vars.insert("kind".into(), json!(reference.kind));
    vars.insert("connection".into(), json!(reference.connection));
    vars.insert("local".into(), local.clone());
    vars.insert("reason".into(), json!(reason));
    vars.insert("field".into(), json!(field));
    vars
}

fn applies(item: &Desired, reference: &Reference, field: &DeclaredField, read: &Call) -> bool {
    if field.waiting() {
        return item.waits_for(read.capability(), &reference.subject);
    }
    field.local() != Some(Local::State) || reference.state.is_some()
}

pub(crate) fn reads<'a>(item: &'a Desired, reference: &'a Reference) -> Vec<(Call, Fields<'a>)> {
    let mut grouped: Vec<(Call, Fields<'a>)> = Vec::new();
    for (name, field) in item.policy.on(&reference.kind) {
        let Some(read) = field.read.as_ref().filter(|read| applies(item, reference, field, read)) else { continue };
        let call =
            Call { action: read.action.clone(), args: read.args_with(&vars(item, reference, &Value::Null, name)) };
        match grouped.iter_mut().find(|(known, _)| known == &call) {
            Some((_, fields)) => fields.push((name, field)),
            None => grouped.push((call, vec![(name, field)])),
        }
    }
    grouped
}

fn local_of(item: &Desired, reference: &Reference, name: &str, local: &Local) -> Option<Value> {
    match local {
        Local::Status => item.status.as_ref().map(|status| json!(status)),
        Local::Impediment => Some(json!(item.impediment.is_some())),
        Local::State => Some(json!(reference.state.clone().unwrap_or_default())),
        Local::Value(_) => item.values.get(name).cloned(),
    }
}

fn adopted(local: &Local, remote: &Value, event: &ExternalEvent) -> Option<Vec<WorkflowEvent>> {
    Some(match local {
        Local::Status => vec![WorkflowEvent::StatusSet(remote.as_str()?.to_owned())],
        Local::Impediment => vec![WorkflowEvent::ImpedimentSet { on: remote.as_bool()?, reason: None }],
        Local::State | Local::Value(_) => vec![WorkflowEvent::ExternalObserved(observed(event))],
    })
}

pub(crate) fn divergence(
    entry: &Entry,
    item: &Desired,
    reference: &Reference,
    read: (&Call, &Value),
    declared: (&str, &DeclaredField),
) -> Option<Divergence> {
    let ((call, found), (name, field)) = (read, declared);
    let kept = field.local()?;
    let remote = found.pointer(field.remote.as_deref()?)?.clone();
    let local = local_of(item, reference, name, &kept)?;
    if agrees(&local, &remote) {
        return None;
    }
    let kind = field.event_for(name, &remote)?;
    let mut data = json!({ "field": name, "from": local, "to": remote, "reconciled": true });
    if kept == Local::State {
        data["state"] = remote.clone();
        data["done"] = json!(remote.as_str().is_some_and(|state| field.ends(state)));
    }
    let id = format!("reconcile:{}:{}:{name}:{local}->{remote}", item.item, reference.subject);
    let event = Synchronizer::synthetic(entry, call.capability(), &kind, &reference.subject, data, id);
    let adopt = adopted(&kept, &remote, &event)?;
    let reapply = field
        .reapply
        .as_ref()
        .map(|again| (again.action.clone(), again.args_with(&vars(item, reference, &local, name))));
    Some(Divergence { field: name.to_owned(), policy: field.rule, local, remote, event, reapply, adopt })
}

fn overwritten(apart: &Apart<'_>, replaced: &Replaced) -> Option<ExternalEvent> {
    let (divergence, subject) = (&apart.divergence, &apart.reference.subject);
    let (field, local, to) = (&divergence.field, &divergence.local, &replaced.to);
    let kind = apart.field.event_for(field, to)?;
    let told = &replaced.told;
    let data = json!({ "field": field, "from": local, "to": to, "overwritten": true, "author": told["author"], "at": told["at"] });
    let when = told["at"].as_str().map_or_else(|| jiff::Timestamp::now().to_string(), str::to_owned);
    let id = format!("reconcile:{}:{subject}:{field}:overwritten:{to}:{when}", apart.item.item);
    Some(Synchronizer::synthetic(apart.entry, apart.read.0.split_once('.')?.0, &kind, subject, data, id))
}

impl Synchronizer {
    pub async fn reconcile_now(&self) -> Result<ReconcileReport, Error> {
        let book = crate::stored::stored(&self.store, Book::load).await?;
        let desired = self.active().await?;
        Ok(self.reconcile_with(&book, &desired).await)
    }

    pub(crate) async fn reconcile_with(&self, book: &Book, desired: &[Desired]) -> ReconcileReport {
        let each: Vec<_> = desired.iter().map(|item| self.reconcile_one(book, desired, item)).collect();
        let parts: Vec<ReconcileReport> = stream::iter(each).buffered(self.config().concurrency).collect().await;
        let mut report = ReconcileReport::default();
        for part in parts {
            report.items += part.items;
            report.corrections += part.corrections;
            report.overtaken += part.overtaken;
            report.errors.extend(part.errors);
        }
        report
    }

    async fn reconcile_one(&self, book: &Book, all: &[Desired], item: &Desired) -> ReconcileReport {
        let mut part = ReconcileReport { items: 1, ..ReconcileReport::default() };
        for reference in item.references.iter().filter(|reference| !reference.done) {
            let held = reference_key(item.item.as_str(), &reference.subject);
            if !self.circuits.lock().unwrap_or_else(PoisonError::into_inner).allow(&held, now_ms()) {
                continue;
            }
            for (read, fields) in reads(item, reference) {
                let Some(entry) = book.resolve_for(&item.owner, reference.connection.as_deref(), read.capability())
                else {
                    continue;
                };
                let outcome = self.reconcile_read(entry, item, reference, &read, &fields).await;
                self.tally(outcome, entry, book, all, &mut part).await;
            }
        }
        part
    }

    async fn tally(
        &self,
        outcome: Result<Settled, Error>,
        entry: &Entry,
        book: &Book,
        all: &[Desired],
        report: &mut ReconcileReport,
    ) {
        match outcome {
            Ok(settled) => {
                report.corrections += settled.corrections;
                report.overtaken += settled.overtaken;
            }
            Err(error) => {
                if error.is_auth() {
                    let _ = self.revoke(&entry.connection.id, &error.to_string(), book, all).await;
                }
                report.errors.push(format!("{}: {error}", entry.connection.id));
            }
        }
    }

    async fn reconcile_read(
        &self,
        entry: &Entry,
        item: &Desired,
        reference: &Reference,
        read: &Call,
        fields: &Fields<'_>,
    ) -> Result<Settled, Error> {
        let connectors = &self.connectors;
        let found = connectors
            .call_for(Some(&TRIGGERED), &entry.connection, &entry.settings, &read.action, &read.args, "")
            .await?;
        let mut settled = Settled::default();
        for (name, field) in fields {
            if let Some(divergence) = divergence(entry, item, reference, (read, &found), (name, field)) {
                let key = reconcile_key(item.item.as_str(), name, &reference.subject);
                if !self.circuits.lock().unwrap_or_else(PoisonError::into_inner).allow(&key, now_ms()) {
                    continue;
                }
                let read = (read.action.as_str(), &found);
                let apart = Apart { entry, item, reference, field, read, divergence };
                settled.add(self.settle(apart).await?);
            }
        }
        Ok(settled)
    }

    async fn unchanged(&self, apart: &Apart<'_>) -> Result<Option<u64>, Error> {
        let (item, divergence) = (apart.item, &apart.divergence);
        let Some(kept) = apart.field.local() else { return Ok(None) };
        let id = item.item.clone();
        let Some(stored) = crate::stored::stored(&self.store, move |store| store.item(&id)).await? else {
            return Ok(None);
        };
        let fresh = desired_of(&stored, item.policy.clone());
        let same = !stored.is_ended()
            && kept_same(item, &fresh, apart.reference, &divergence.field, &kept)
            && !pushing(&stored, &kept, divergence);
        Ok(same.then_some(stored.version))
    }

    async fn settle(&self, apart: Apart<'_>) -> Result<Settled, Error> {
        let Some(version) = self.unchanged(&apart).await? else { return Ok(Settled::default()) };
        let result = match apart.divergence.policy {
            FieldPolicy::Remote => self.adopt(&apart, version, "adopted").await,
            FieldPolicy::Local => self.keep_local(&apart, version).await,
            FieldPolicy::Event => self.announce(&apart, version).await,
        };
        if result.is_ok() {
            let key = reconcile_key(apart.item.item.as_str(), &apart.divergence.field, &apart.reference.subject);
            self.circuits.lock().unwrap_or_else(PoisonError::into_inner).success(&key);
        }
        result
    }

    fn circuit_fail(&self, apart: &Apart<'_>, class: ErrorClass) {
        let item = apart.item.item.as_str();
        let subject = &apart.reference.subject;
        let field = &apart.divergence.field;
        let key = reconcile_key(item, field, subject);
        let held = reference_key(item, subject);
        let (trip, cool) = match class {
            ErrorClass::Permanent | ErrorClass::Auth => (Trip::Permanent, self.config().slow_poll.as_millis() as u64),
            _ => (
                Trip::Transient,
                u64::try_from(self.config().fast_poll.as_millis()).unwrap_or(u64::MAX).saturating_mul(20),
            ),
        };
        let now = now_ms();
        let mut circuits = self.circuits.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = circuits.fail(&key, now, trip, cool);
        if matches!(trip, Trip::Permanent) {
            circuits.fail(&held, now, trip, cool);
        }
        if opened {
            tracing::warn!(circuit = %key, ?trip, "reconcile opened the circuit");
        }
    }

    async fn announce(&self, apart: &Apart<'_>, mut version: u64) -> Result<Settled, Error> {
        let (connection, item) = (&apart.entry.connection, &apart.item.item);
        let mut event = apart.divergence.event.clone();
        if self.store.was_seen(connection.id.as_str(), &event.id)? {
            return Ok(Settled::default());
        }
        self.connectors.canonical(&connection.provider, &mut event);
        for _ in 0..TRIES {
            let heard = self.sink.announce_at(&event, item, version, &[apart.told("event")]).await?;
            if heard == Announced::Heard {
                self.store.mark_seen(connection.id.as_str(), &event.id)?;
                return Ok(Settled::corrected());
            }
            let Some(fresh) = self.unchanged(apart).await? else { break };
            if heard == Announced::Unheard {
                return self.keep_local(apart, fresh).await;
            }
            version = fresh;
        }
        Ok(Settled::overtaken())
    }

    async fn adopt(&self, apart: &Apart<'_>, mut version: u64, action: &str) -> Result<Settled, Error> {
        let mut events = apart.divergence.adopt.clone();
        events.push(apart.told(action));
        for _ in 0..TRIES {
            if self.sink.record_at(&apart.item.item, version, &events).await? {
                return Ok(Settled::corrected());
            }
            let Some(fresh) = self.unchanged(apart).await? else { break };
            version = fresh;
        }
        Ok(Settled::overtaken())
    }

    async fn condition(&self, entry: &Entry, action: &str) -> Option<Condition> {
        let offered = self.connectors.offered_to(&entry.connection).await.ok()?;
        offered.action(action)?.condition.clone()
    }

    async fn keep_local(&self, apart: &Apart<'_>, version: u64) -> Result<Settled, Error> {
        let Some((action, args)) = &apart.divergence.reapply else {
            return self.adopt(apart, version, "observed").await;
        };
        let key = format!("{}/reconcile/{}", apart.item.item, apart.divergence.field);
        let entry = apart.entry;
        let condition = self.condition(entry, action).await;
        let carried = condition.as_ref().and_then(|condition| condition.carried(apart.read, args));
        let sent = carried.as_ref().unwrap_or(args);
        let write = self.connectors.call_for(Some(&TRIGGERED), &entry.connection, &entry.settings, action, sent, &key);
        let answer = match write.await {
            Err(error) if carried.is_some() && error.class == connectors::ErrorClass::Conflict => {
                return Ok(Settled::overtaken());
            }
            Err(error) => {
                let wrapped = Error::Action(error);
                self.circuit_fail(apart, wrapped.class());
                return Err(wrapped);
            }
            Ok(answer) => answer,
        };
        let overtaken = usize::from(self.unchanged(apart).await?.is_none());
        self.sink.record(&apart.item.item, &[apart.told("reapplied")]).await?;
        if let Some(replaced) = carried.and(condition).and_then(|condition| condition.replaced(&answer)) {
            self.overwrote(apart, &replaced).await?;
        }
        Ok(Settled { corrections: 1, overtaken })
    }

    async fn overwrote(&self, apart: &Apart<'_>, replaced: &Replaced) -> Result<(), Error> {
        let divergence = &apart.divergence;
        let told = reconciled(&divergence.field, divergence.local.clone(), replaced.to.clone(), "overwritten");
        self.sink.record(&apart.item.item, &[told]).await?;
        if divergence.policy != FieldPolicy::Event {
            return Ok(());
        }
        let Some(mut event) = overwritten(apart, replaced) else { return Ok(()) };
        self.connectors.canonical(&apart.entry.connection.provider, &mut event);
        if self.sink.deliver(&event).await? + self.sink.trigger(&event).await? == 0 {
            self.sink.record(&apart.item.item, &[WorkflowEvent::ExternalObserved(observed(&event))]).await?;
        }
        Ok(())
    }
}
