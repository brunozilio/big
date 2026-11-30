use connectors::ExternalEvent;
use domain::effect::EffectOutcome;
use domain::workflow::{ItemId, WorkflowEvent};
use serde_json::{Value, json};
use std::sync::PoisonError;
use sync::Announced;

use crate::api::Orchestrator;
use crate::error::Result;
use crate::provenance;
use crate::resources::Origin;
use crate::shared::{EventWait, resolution};

struct Started {
    workflow: String,
    input: Value,
}

fn valued(event: &ExternalEvent) -> Value {
    serde_json::to_value(event).unwrap_or(Value::Null)
}

impl Orchestrator {
    pub fn deliver_event(&self, event: &ExternalEvent) -> Result<usize> {
        let value = valued(event);
        crate::anchored::keep(&self.shared, event, &value)?;
        let matched = {
            let mut waits = self.shared.waits.lock().unwrap_or_else(PoisonError::into_inner);
            let (hit, kept): (Vec<_>, Vec<_>) = waits.drain(..).partition(|wait| wait.takes(event, &value));
            *waits = kept;
            hit
        };
        let mut woken: Vec<ItemId> = Vec::new();
        for wait in matched {
            if self.shared.resolve(&wait.item, &wait.key, EffectOutcome::Ok { value: value.clone() })?
                && !woken.contains(&wait.item)
            {
                woken.push(wait.item);
            }
        }
        Ok(woken.len())
    }

    pub fn announce_at(
        &self,
        event: &ExternalEvent,
        id: &ItemId,
        version: u64,
        told: &[WorkflowEvent],
    ) -> Result<Announced> {
        let value = valued(event);
        let heard = match self.claimed(event, &value, (id, version, told))? {
            None => return Ok(Announced::Overtaken),
            Some(waits) if waits.is_empty() => match self.started_by(event, &value)? {
                None => Announced::Unheard,
                Some(_) if !self.record_at(id, version, told)? => return Ok(Announced::Overtaken),
                Some(started) => {
                    self.create_with(&started.workflow, started.input, None)?;
                    Announced::Heard
                }
            },
            Some(waits) => {
                for wait in waits.iter().filter(|wait| &wait.item != id) {
                    self.shared.resolve(&wait.item, &wait.key, EffectOutcome::Ok { value: value.clone() })?;
                }
                self.shared.wake(id, crate::events::Wake::Poke);
                Announced::Heard
            }
        };
        crate::anchored::keep(&self.shared, event, &value)?;
        Ok(heard)
    }

    fn still_open(&self, wait: &EventWait) -> bool {
        let Ok(state) = self.shared.item(&wait.item) else { return false };
        let open = state.effects.get(&wait.key.to_string()).is_some_and(|entry| entry.outcome.is_none());
        open && !state.is_ended()
    }

    fn claimed(
        &self,
        event: &ExternalEvent,
        value: &Value,
        (id, version, told): (&ItemId, u64, &[WorkflowEvent]),
    ) -> Result<Option<Vec<EventWait>>> {
        let mut waits = self.shared.waits.lock().unwrap_or_else(PoisonError::into_inner);
        let hit = |wait: &EventWait| wait.takes(event, value) && self.still_open(wait);
        let (hit, kept): (Vec<EventWait>, Vec<EventWait>) = waits.iter().cloned().partition(hit);
        if hit.is_empty() {
            return Ok(Some(hit));
        }
        let state = self.shared.item(id)?;
        let outcome = EffectOutcome::Ok { value: value.clone() };
        let own = hit.iter().filter(|wait| &wait.item == id);
        let resolved = own.filter_map(|wait| resolution(&state, &wait.key, outcome.clone())).flatten();
        let events: Vec<WorkflowEvent> = told.iter().cloned().chain(resolved).collect();
        if !self.shared.append_at(id, version, &events)? {
            return Ok(None);
        }
        *waits = kept;
        Ok(Some(hit))
    }

    pub fn trigger(&self, event: &ExternalEvent) -> Result<usize> {
        let Some(started) = self.started_by(event, &valued(event))? else { return Ok(0) };
        self.create_with(&started.workflow, started.input, None)?;
        Ok(1)
    }

    fn started_by(&self, event: &ExternalEvent, value: &Value) -> Result<Option<Started>> {
        let existing = self.shared.store.items()?;
        if provenance::owned(&existing, &event.subject) {
            return Ok(None);
        }
        let kind = crate::triggers::source_of(&self.shared.config.connectors, event);
        let title = value["data"]["title"].as_str().unwrap_or(&event.subject).to_owned();
        let source = json!({ "kind": kind, "connection": event.connection, "subject": event.subject });
        let mut input = json!({ "title": title, "sources": [source], "event": value });
        provenance::attach(&self.shared.store, &mut input, value);
        let fresh: Vec<String> = self
            .triggered(&event.names(), value, &input)
            .into_iter()
            .map(|fired| fired.workflow)
            .filter(|workflow| {
                !existing.iter().any(|item| &item.workflow == workflow && domain::workflow::reference::mentions(&item.input, &event.subject))
            })
            .collect();
        let resources = self.shared.resources_for(&input);
        let custom =
            |workflow: &&String| resources.workflow(workflow).is_some_and(|found| found.origin != Origin::Builtin);
        let workflow = fresh.iter().find(custom).or(fresh.first()).cloned();
        Ok(workflow.map(|workflow| Started { workflow, input }))
    }
}
