use std::collections::BTreeMap;

use connectors::ExternalEvent;
use domain::connection::Connection;
use domain::effect::{Effect, EffectOutcome};
use domain::workflow::reference::{self, REFERENCE, REFERENCES};
use domain::workflow::{EffectEntry, Impediment, ItemId, Observed, Reference, WorkItem};
use serde_json::Value;

use crate::policy::ReconcilePolicy;

#[derive(Clone, Debug, PartialEq)]
pub struct Wait {
    pub kind: String,
    pub filter: Value,
}

impl Wait {
    pub fn capability(&self) -> &str {
        self.kind.split_once('.').map_or(self.kind.as_str(), |(capability, _)| capability)
    }

    pub fn connection(&self) -> Option<&str> {
        self.filter.get("connection").and_then(Value::as_str)
    }

    pub fn subject(&self) -> Option<&str> {
        self.filter.get("subject").and_then(Value::as_str)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Desired {
    pub item: ItemId,
    pub workflow: String,
    pub status: Option<String>,
    pub impediment: Option<Impediment>,
    pub references: Vec<Reference>,
    pub waits: Vec<Wait>,
    pub policy: ReconcilePolicy,
    pub values: BTreeMap<String, Value>,
    pub owner: String,
}

impl Desired {
    pub fn subjects(&self) -> Vec<String> {
        self.references.iter().map(|reference| reference.subject.clone()).collect()
    }

    pub fn concerns(&self, event: &ExternalEvent) -> bool {
        self.references.iter().any(|reference| reference.subject == event.subject)
    }

    pub fn waits_on(&self, connection: &Connection) -> bool {
        self.waits.iter().any(|wait| {
            let space = wait.capability();
            (connection.offers(&space.into()) || connection.provider.as_str() == space)
                && wait.connection().is_none_or(|id| id == connection.id.as_str())
        })
    }

    pub fn waits_for(&self, capability: &str, subject: &str) -> bool {
        self.waits.iter().any(|wait| wait.capability() == capability || wait.subject() == Some(subject))
    }

    pub fn uses(&self, connection: &str) -> bool {
        self.references.iter().any(|reference| reference.connection.as_deref() == Some(connection))
    }

    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Reference> + 'a {
        self.references.iter().filter(move |reference| reference.kind == kind)
    }

    fn learn(&mut self, found: &Value) {
        for reference in Reference::listed(found) {
            reference::keep(&mut self.references, reference);
        }
    }

    pub fn observe(&mut self, subject: &str, data: &Value) {
        for reference in self.references.iter_mut().filter(|reference| reference.subject == subject) {
            reference.observe(data);
        }
    }

    fn settle_ends(&mut self) {
        for reference in &mut self.references {
            let state = reference.state.as_deref().unwrap_or_default();
            if !state.is_empty() && self.policy.ends(&reference.kind, state) {
                reference.done = true;
            }
        }
    }
}

fn ordered(item: &WorkItem) -> Vec<&EffectEntry> {
    let mut entries: Vec<&EffectEntry> = item.effects.values().collect();
    entries.sort_by_key(|entry| entry.request.key.seq);
    entries
}

fn text(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
}

fn event_of(outcome: Option<&EffectOutcome>) -> Option<(String, Value)> {
    let Some(EffectOutcome::Ok { value }) = outcome else { return None };
    Some((text(value, "subject")?, value.get("data").cloned().unwrap_or(Value::Null)))
}

pub fn desired_of(item: &WorkItem, policy: ReconcilePolicy) -> Desired {
    let mut desired = Desired {
        item: item.id.clone(),
        workflow: item.workflow.clone(),
        status: item.status.clone(),
        impediment: item.impediment.clone(),
        references: reference::sources(&item.input),
        waits: Vec::new(),
        values: BTreeMap::new(),
        policy,
        owner: domain::principal::owner_in(&item.input).to_owned(),
    };
    let entries = ordered(item);
    for entry in &entries {
        match (&entry.request.effect, &entry.outcome) {
            (Effect::ConnectorCall(_), Some(EffectOutcome::Ok { value })) => desired.learn(&value[REFERENCE]),
            (Effect::WaitEvent { kind, filter, .. }, None) => {
                desired.waits.push(Wait { kind: kind.clone(), filter: filter.clone() });
            }
            _ => {}
        }
    }
    item.steps.iter().for_each(|step| desired.learn(&step.output[REFERENCES]));
    let waited = entries
        .iter()
        .filter(|entry| matches!(entry.request.effect, Effect::WaitEvent { .. }))
        .filter_map(|entry| event_of(entry.outcome.as_ref()));
    for (subject, data) in waited {
        desired.observe(&subject, &data);
    }
    let mut seen: Vec<_> = item.observed.values().collect();
    seen.sort_by_key(|seen| seen.at);
    seen.iter().for_each(|seen| desired.observe(&seen.subject, &seen.data));
    desired.settle_ends();
    desired.values = declared_values(item, &desired.policy, &seen);
    desired
}

pub fn references_of(item: &WorkItem, policy: ReconcilePolicy) -> Vec<Reference> {
    desired_of(item, policy).references
}

fn declared_values(item: &WorkItem, policy: &ReconcilePolicy, seen: &[&Observed]) -> BTreeMap<String, Value> {
    let mut values = BTreeMap::new();
    for (name, pointer) in policy.values() {
        let outputs = item.steps.iter().rev().map(|step| &step.output);
        let mut found = outputs.chain(std::iter::once(&item.input)).find_map(|place| place.pointer(pointer)).cloned();
        let mut adopted =
            seen.iter().filter(|seen| seen.data["reconciled"] == Value::Bool(true) && seen.data["field"] == name);
        if let Some(last) = adopted.next_back() {
            found = Some(last.data["to"].clone());
        }
        if let Some(value) = found {
            values.insert(name.to_owned(), value);
        }
    }
    values
}

#[cfg(test)]
mod tests;
