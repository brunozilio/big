use domain::effect::{Effect, EffectOutcome, IdempotencyKey};
use domain::workflow::{Assignee, EffectEntry, ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};

use crate::api::Orchestrator;
use crate::error::{Error, Result};
use crate::events::Wake;
use crate::shared::resolution;

pub const LATE: &str = "late";

#[derive(Debug, Clone, Copy)]
pub struct Answer<'a> {
    pub step: &'a str,
    pub asked: Option<&'a str>,
    pub action: &'a str,
    pub payload: &'a Value,
    pub by: &'a str,
}

impl Answer<'_> {
    fn value(&self) -> Value {
        json!({ "action": self.action, "values": self.payload, "by": self.by })
    }

    fn given(&self, key: &IdempotencyKey) -> WorkflowEvent {
        WorkflowEvent::HumanInput {
            step: key.step.clone(),
            branch: key.branch.clone(),
            action: self.action.to_owned(),
            payload: self.payload.clone(),
        }
    }
}

enum Place {
    Open(IdempotencyKey),
    Keep(IdempotencyKey),
    Gone,
    Nowhere,
}

fn human(entry: &EffectEntry) -> bool {
    matches!(entry.request.effect, Effect::WaitHuman { .. })
}

fn questions(item: &WorkItem) -> Vec<&EffectEntry> {
    let mut found: Vec<&EffectEntry> = item.effects.values().filter(|entry| human(entry)).collect();
    found.sort_by_key(|entry| entry.request.key.seq);
    found
}

fn of_asked<'a>(all: &[&'a EffectEntry], asked: &str) -> Option<&'a EffectEntry> {
    all.iter().find(|entry| entry.request.key.to_string() == asked).copied()
}

fn beside(left: &EffectEntry, right: &EffectEntry) -> bool {
    let (left, right) = (&left.request.key, &right.request.key);
    left.step == right.step && left.attempt == right.attempt
}

fn late(entry: &EffectEntry, all: &[&EffectEntry]) -> Place {
    let next = all.iter().find(|other| beside(entry, other) && other.request.key.seq > entry.request.key.seq);
    let again = next.filter(|next| next.request.effect == entry.request.effect);
    let cancelled = entry.outcome == Some(EffectOutcome::Cancelled);
    match (cancelled, next, again) {
        (true, _, Some(again)) if again.outcome.is_none() => Place::Open(again.request.key.clone()),
        (true, None, _) if entry.progress[LATE].is_null() => Place::Keep(entry.request.key.clone()),
        _ => Place::Gone,
    }
}

fn place(item: &WorkItem, answer: &Answer<'_>) -> Place {
    let all = questions(item);
    let placed = |entry: &EffectEntry| match entry.outcome {
        None => Place::Open(entry.request.key.clone()),
        Some(_) => late(entry, &all),
    };
    if let Some(asked) = answer.asked {
        return of_asked(&all, asked).map_or(Place::Gone, placed);
    }
    let open: Vec<&EffectEntry> = all.iter().filter(|entry| entry.outcome.is_none()).copied().collect();
    let of_step = |entry: &&&EffectEntry| entry.request.key.step == answer.step;
    if let Some(found) = open.iter().find(of_step) {
        return placed(found);
    }
    let cancelled = all.iter().rev().find(of_step).filter(|last| last.outcome == Some(EffectOutcome::Cancelled));
    match (open.as_slice(), cancelled) {
        ([only], None) => placed(only),
        ([only], Some(_)) if only.request.key.step.is_empty() => placed(only),
        (_, Some(last)) => placed(last),
        _ => Place::Nowhere,
    }
}

pub fn question(item: &WorkItem, step: &str) -> Option<String> {
    let open = |entry: &&EffectEntry| entry.outcome.is_none() && entry.request.key.step == step;
    questions(item).into_iter().rev().find(open).map(|entry| entry.request.key.to_string())
}

impl Orchestrator {
    pub fn human_input(&self, id: &ItemId, step: &str, action: &str, payload: Value) -> Result<()> {
        self.human_input_by(id, step, action, payload, "human")
    }

    pub fn human_input_by(&self, id: &ItemId, step: &str, action: &str, payload: Value, by: &str) -> Result<()> {
        self.answer(id, &Answer { step, asked: None, action, payload: &payload, by })
    }

    pub fn answer(&self, id: &ItemId, answer: &Answer<'_>) -> Result<()> {
        if let Place::Open(key) = place(&self.shared.item(id)?, answer) {
            crate::deadlines::receipt(&self.shared, id, &key, answer.by)?;
        }
        let mut found = Place::Nowhere;
        let kept = self.shared.append_if(id, |state| {
            found = place(state, answer);
            match &found {
                Place::Open(key) => {
                    let outcome = EffectOutcome::Ok { value: answer.value() };
                    let resolved = resolution(state, key, outcome)?;
                    Some(std::iter::once(answer.given(key)).chain(resolved).collect())
                }
                Place::Keep(key) => {
                    let data = json!({ LATE: answer.value() });
                    Some(vec![WorkflowEvent::EffectProgress { key: key.clone(), data }])
                }
                Place::Gone | Place::Nowhere => None,
            }
        })?;
        if !kept && matches!(found, Place::Open(_) | Place::Keep(_)) {
            found = Place::Gone;
        }
        let (item, step) = (id.to_string(), answer.step.to_owned());
        match found {
            Place::Open(key) => {
                self.shared.wake(id, Wake::Poke);
                crate::deadlines::answered(&self.shared, id, &key)
            }
            Place::Keep(_) => Err(Error::Late { item, step, kept: true }),
            Place::Gone => Err(Error::Late { item, step, kept: false }),
            Place::Nowhere => Err(Error::NotWaiting { item, step }),
        }
    }

    pub fn assigned(&self, id: &ItemId, step: &str, asked: Option<&str>) -> Result<Option<Assignee>> {
        let item = self.shared.item(id)?;
        let all = questions(&item);
        let last = || all.iter().rev().find(|entry| entry.request.key.step == step).copied();
        let entry = match asked {
            Some(asked) => of_asked(&all, asked),
            None => last(),
        };
        Ok(entry.and_then(|entry| match &entry.request.effect {
            Effect::WaitHuman { assign, .. } => assign.clone(),
            _ => None,
        }))
    }
}
