use std::sync::{Arc, PoisonError};

use connectors::ExternalEvent;
use domain::connection::{Capability, ConnectionId};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};

use crate::api::Orchestrator;
use crate::error::Result;
use crate::events::Wake;
use crate::links::{CAPABILITY, admitted, application_of, claimed_by_peers};
use crate::platform_events::{Logged, Table, Told};
use crate::shared::Shared;

pub const ACCEPTING: &str = "accepting";

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub item: ItemId,
    pub kind: &'static str,
    pub told: Told,
    pub version: u64,
}

pub fn told(table: Table, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Vec<Progress> {
    let mut found: Vec<Progress> = events
        .iter()
        .rev()
        .zip((0..=version).rev())
        .flat_map(|(event, version)| {
            let logged = table.iter().rev().filter_map(|known| Some((known.name, known.logged.as_ref()?)));
            logged.filter_map(move |(kind, logged)| {
                Some(Progress { item: item.clone(), kind, told: (logged.tells)(event)?, version })
            })
        })
        .collect();
    found.reverse();
    found
}

pub fn event_of(progress: &Progress, item: &WorkItem) -> ExternalEvent {
    let mut data = json!({
        "item": progress.item,
        "workflow": item.workflow,
        "application": application_of(item),
        "title": crate::views::item_json(item)["title"],
    });
    domain::workflow::merge_patch(&mut data, &progress.told.data);
    ExternalEvent {
        id: format!("{}/{}/{}", progress.item, progress.told.part, progress.version),
        connection: ConnectionId::from(CAPABILITY),
        capability: Capability::from(CAPABILITY),
        kind: progress.kind.to_owned(),
        subject: progress.item.to_string(),
        data,
        at: jiff::Timestamp::now(),
        scope: String::new(),
        aliases: Vec::new(),
    }
}

pub fn told_since(
    shared: &Shared,
    (kind, logged): (&'static str, &Logged),
    since: i64,
) -> Result<Vec<(i64, ExternalEvent)>> {
    let mut found = Vec::new();
    for (item, version, at, event) in shared.store.events_since(logged.marker, since)? {
        let Some(told) = (logged.tells)(&event) else { continue };
        let Ok(origin) = shared.item(&item) else { continue };
        let mut event = event_of(&Progress { item, kind, told, version }, &origin);
        event.at = jiff::Timestamp::from_millisecond(at).unwrap_or(event.at);
        found.push((at, event));
    }
    Ok(found)
}

pub fn watch(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    let owner = Arc::clone(&shared);
    owner.spawn(async move {
        loop {
            let notified = shared.progressing.notified();
            let pending: Vec<Progress> =
                std::mem::take(&mut *shared.progress.lock().unwrap_or_else(PoisonError::into_inner));
            if pending.is_empty() {
                notified.await;
                continue;
            }
            let worker = Arc::clone(&shared);
            let done = tokio::task::spawn_blocking(move || {
                let orchestrator = Orchestrator::of(worker);
                for progress in pending {
                    if let Err(error) = orchestrator.announce(&progress) {
                        tracing::warn!(item = %progress.item, %error, "the progress of an item could not be announced");
                    }
                }
            });
            let _ = done.await;
        }
    });
}

fn trigger_of(shape: &Value, kind: &str) -> Value {
    let triggers = shape["triggers"].as_array().cloned().unwrap_or_default();
    triggers.into_iter().find(|on| on["kind"] == kind).unwrap_or(Value::Null)
}

fn fresh_input(trigger: &Value, origin: &WorkItem, event: &Value) -> Value {
    let mut input = json!({ "title": trigger["title"].as_str().unwrap_or_default(), "event": event });
    for field in ["application", "language", "model", "effort"] {
        if !origin.input[field].is_null() {
            input[field] = origin.input[field].clone();
        }
    }
    input
}

impl Orchestrator {
    pub(crate) fn announce(&self, progress: &Progress) -> Result<usize> {
        let origin = self.shared.item(&progress.item)?;
        let event = event_of(progress, &origin);
        self.deliver_event(&event)?;
        self.offer(&event, &origin)
    }

    pub(crate) fn offer(&self, event: &ExternalEvent, origin: &WorkItem) -> Result<usize> {
        let value = serde_json::to_value(event).unwrap_or(Value::Null);
        let all = self.shared.store.items()?;
        let mut made = 0;
        for workflow in self.triggered(&event.names(), &value, &origin.input) {
            if workflow == origin.workflow || claimed_by_peers(&all, &workflow).contains(&origin.id) {
                continue;
            }
            let Some(shape) = self.shape_within(&workflow, &origin.input) else { continue };
            if !admitted(&self.shared, &origin.input, &workflow, origin) {
                continue;
            }
            let trigger = trigger_of(&shape, &event.kind);
            let accepting = trigger["route"] == ACCEPTING;
            let open = all.iter().find(|peer| {
                peer.workflow == workflow
                    && !peer.is_ended()
                    && peer.accepting
                    && application_of(peer) == application_of(origin)
            });
            if let Some(open) = open.filter(|_| accepting) {
                self.shared.wake(&open.id, Wake::Poke);
                continue;
            }
            let id = self.create_with(&workflow, fresh_input(&trigger, origin, &value), None)?;
            if accepting {
                self.shared.append(&id, &[WorkflowEvent::Accepting { on: true }])?;
            }
            made += 1;
        }
        Ok(made)
    }
}
