use connectors::ExternalEvent;
use domain::effect::Effect;
use domain::workflow::{Reference, WorkItem, WorkflowEvent};
use futures_util::stream::{self, StreamExt};
use serde_json::{Map, Value, json};

use crate::book::{Book, Entry};
use crate::desired::{Desired, desired_of};
use crate::error::Error;
use crate::policy::{Call, DeclaredField, FieldPolicy, Local};
use crate::runner::{ReconcileReport, Synchronizer, observed, reconciled};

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
    let known = fresh.references.iter().find(|known| known.kind == reference.kind && known.subject == reference.subject);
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
            report.errors.extend(part.errors);
        }
        report
    }

    async fn reconcile_one(&self, book: &Book, all: &[Desired], item: &Desired) -> ReconcileReport {
        let mut part = ReconcileReport { items: 1, ..ReconcileReport::default() };
        for reference in item.references.iter().filter(|reference| !reference.done) {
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
        outcome: Result<usize, Error>,
        entry: &Entry,
        book: &Book,
        all: &[Desired],
        report: &mut ReconcileReport,
    ) {
        match outcome {
            Ok(corrections) => report.corrections += corrections,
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
    ) -> Result<usize, Error> {
        let connectors = &self.connectors;
        let found = connectors
            .call_for(Some(&TRIGGERED), &entry.connection, &entry.settings, &read.action, &read.args, "")
            .await?;
        let mut corrections = 0;
        for (name, field) in fields {
            if let Some(divergence) = divergence(entry, item, reference, (read, &found), (name, field))
                && self.unchanged(item, reference, field, &divergence).await?
            {
                corrections += self.settle(entry, item, divergence).await?;
            }
        }
        Ok(corrections)
    }

    async fn unchanged(
        &self,
        item: &Desired,
        reference: &Reference,
        field: &DeclaredField,
        divergence: &Divergence,
    ) -> Result<bool, Error> {
        let Some(kept) = field.local() else { return Ok(false) };
        let id = item.item.clone();
        let Some(stored) = crate::stored::stored(&self.store, move |store| store.item(&id)).await? else {
            return Ok(false);
        };
        let fresh = desired_of(&stored, item.policy.clone());
        Ok(!stored.is_ended()
            && kept_same(item, &fresh, reference, &divergence.field, &kept)
            && !pushing(&stored, &kept, divergence))
    }

    async fn settle(&self, entry: &Entry, item: &Desired, divergence: Divergence) -> Result<usize, Error> {
        let action = match divergence.policy {
            FieldPolicy::Remote => {
                self.sink.record(&item.item, &divergence.adopt).await?;
                "adopted"
            }
            FieldPolicy::Local => self.keep_local(entry, item, &divergence).await?,
            FieldPolicy::Event => match self.announce(entry, &divergence.event).await? {
                None => return Ok(0),
                Some(0) => self.keep_local(entry, item, &divergence).await?,
                Some(_) => "event",
            },
        };
        let event = reconciled(&divergence.field, divergence.local, divergence.remote, action);
        self.sink.record(&item.item, &[event]).await?;
        Ok(1)
    }

    async fn keep_local(&self, entry: &Entry, item: &Desired, divergence: &Divergence) -> Result<&'static str, Error> {
        let Some((action, args)) = &divergence.reapply else {
            self.sink.record(&item.item, &divergence.adopt).await?;
            return Ok("observed");
        };
        let key = format!("{}/reconcile/{}", item.item, divergence.field);
        self.connectors.call_for(Some(&TRIGGERED), &entry.connection, &entry.settings, action, args, &key).await?;
        Ok("reapplied")
    }

    async fn announce(&self, entry: &Entry, event: &ExternalEvent) -> Result<Option<usize>, Error> {
        let connection = entry.connection.id.as_str();
        if self.store.was_seen(connection, &event.id)? {
            return Ok(None);
        }
        let mut event = event.clone();
        self.connectors.canonical(&entry.connection.provider, &mut event);
        let handled = self.sink.deliver(&event).await? + self.sink.trigger(&event).await?;
        if handled > 0 {
            self.store.mark_seen(connection, &event.id)?;
        }
        Ok(Some(handled))
    }
}
