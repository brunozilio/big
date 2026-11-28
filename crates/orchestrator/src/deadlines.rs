use std::sync::Arc;
use std::time::Duration;

use domain::calendar::Calendar;
use domain::effect::{Effect, EffectOutcome, IdempotencyKey};
use domain::safety::permission::AskOutcome;
use domain::workflow::{BusinessHours, Deadline, Due, ItemId, Sla, WorkItem, WorkflowEvent};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::api::Orchestrator;
use crate::error::Result;
use crate::shared::{Shared, now_ms};

#[derive(Debug, Clone)]
pub struct Deadlines {
    pub enabled: bool,
    pub tick: Duration,
    pub zone: TimeZone,
}

fn zone(name: &str) -> Option<TimeZone> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    TimeZone::get(name).map_err(|error| tracing::warn!(%error, name, "the deadline time zone is unknown")).ok()
}

impl Deadlines {
    pub fn from_config() -> Deadlines {
        let seconds = brand::workflow::SLA_TICK_SECONDS.trim().parse().unwrap_or(60_u64).max(1);
        Deadlines {
            enabled: true,
            tick: Duration::from_secs(seconds),
            zone: zone(brand::workflow::SLA_ZONE).unwrap_or(TimeZone::UTC),
        }
    }

    pub fn hours(&self, declared: Option<&Value>) -> BusinessHours {
        let Some(declared) = declared else { return BusinessHours::wall() };
        let calendar = Calendar::declared(declared).unwrap_or_else(|error| {
            tracing::warn!(%error, "the deadline calendar is not readable; only the weekend is skipped");
            Calendar::default()
        });
        let zone = declared["zone"].as_str().and_then(zone).unwrap_or_else(|| self.zone.clone());
        BusinessHours::of(calendar, zone)
    }
}

fn waiting(item: &WorkItem, key: &str) -> Option<(IdempotencyKey, Sla, Option<domain::workflow::Assignee>)> {
    let entry = item.effects.get(key).filter(|entry| entry.outcome.is_none())?;
    let Effect::WaitHuman { sla: Some(sla), assign, .. } = &entry.request.effect else { return None };
    let run = item.step(&entry.request.key.step, entry.request.key.branch.as_deref());
    let current = run.and_then(|run| run.assign.clone()).or_else(|| assign.clone());
    Some((entry.request.key.clone(), sla.clone(), current))
}

pub fn answered(shared: &Shared, item: &ItemId, key: &IdempotencyKey) -> Result<()> {
    let state = shared.item(item)?;
    let lapsed = state.deadlines.get(&key.to_string()).is_some_and(|deadline| deadline.expired);
    let ours = state.impediment.as_ref().is_some_and(|found| crate::texts::is_waiting_answer(found.reason.as_deref()));
    if lapsed && ours && !state.is_ended() {
        shared.append(item, &[WorkflowEvent::ImpedimentSet { on: false, reason: None }])?;
    }
    Ok(())
}

pub fn deliver(shared: &Shared, item: &ItemId, key: &IdempotencyKey) -> Result<()> {
    let state = shared.item(item)?;
    let id = key.to_string();
    if state.deadlines.contains_key(&id) {
        return Ok(());
    }
    let Some((key, sla, to)) = waiting(&state, &id) else { return Ok(()) };
    let at = u64::try_from(now_ms()).unwrap_or(0);
    let (due, remind) = sla.plan(&shared.config.deadlines.hours(sla.calendar.as_ref()), at);
    let notified = WorkflowEvent::Notified { key: key.clone(), at, to, due: Some(due), remind };
    shared.note_open(item, &key, &[notified])?;
    Ok(())
}

fn expired(at: u64, deadline: &Deadline) -> EffectOutcome {
    let when = i64::try_from(at).ok().and_then(|at| jiff::Timestamp::from_millisecond(at).ok());
    let value = json!({
        "outcome": AskOutcome::Expired.word(),
        "at": when.map(|when| when.to_string()),
        "escalations": deadline.level,
    });
    EffectOutcome::Ok { value }
}

fn advance(shared: &Shared, item: &WorkItem, (key, deadline): (&str, &Deadline), now: u64) -> Result<bool> {
    let Some((key, sla, to)) = waiting(item, key) else { return Ok(false) };
    let Some(due) = deadline.due(&sla, now) else { return Ok(false) };
    let event = match due {
        Due::Remind => WorkflowEvent::Notified { key: key.clone(), at: now, to, due: None, remind: Vec::new() },
        Due::Escalate(next) => {
            let (due, remind) = sla.plan(&shared.config.deadlines.hours(sla.calendar.as_ref()), now);
            WorkflowEvent::Escalated { key: key.clone(), at: now, to: next, due, remind }
        }
        Due::Expire if sla.ends => {
            let ended = vec![WorkflowEvent::Expired { key: key.clone(), at: now }];
            return shared.resolve_after(&item.id, &key, expired(now, deadline), ended);
        }
        Due::Expire => {
            let reason = Some(crate::texts::waiting_answer(crate::texts::of_item(shared, &item.id)).to_owned());
            let impeded = WorkflowEvent::ImpedimentSet { on: true, reason };
            return shared.note_open(&item.id, &key, &[WorkflowEvent::Expired { key: key.clone(), at: now }, impeded]);
        }
    };
    shared.note_open(&item.id, &key, &[event])
}

impl Orchestrator {
    pub fn tick_deadlines(&self, now: u64) -> Result<usize> {
        let mut moved = 0;
        for item in self.shared.store.active_items()? {
            if item.deadlines.is_empty() || item.is_ended() {
                continue;
            }
            for (key, deadline) in &item.deadlines {
                if advance(&self.shared, &item, (key, deadline), now)? {
                    moved += 1;
                }
            }
        }
        Ok(moved)
    }

    pub fn acknowledge(&self, item: &ItemId, step: &str, by: &str) -> Result<bool> {
        let state = self.shared.item(item)?;
        let open = state.deadlines.iter().filter(|(_, deadline)| !deadline.acked);
        let found = open.filter_map(|(key, _)| waiting(&state, key)).find(|(key, _, _)| key.step == step);
        let Some((key, _, _)) = found else { return Ok(false) };
        let at = u64::try_from(now_ms()).unwrap_or(0);
        self.shared.note_open(item, &key, &[WorkflowEvent::Acked { key: key.clone(), at, by: by.to_owned() }])
    }
}

pub fn watch(shared: &Arc<Shared>) {
    let deadlines = shared.config.deadlines.clone();
    if !deadlines.enabled {
        return;
    }
    let weak = Arc::downgrade(shared);
    shared.spawn(async move {
        loop {
            tokio::time::sleep(deadlines.tick).await;
            let Some(shared) = weak.upgrade() else { return };
            let orchestrator = Orchestrator::of(shared);
            let now = u64::try_from(now_ms()).unwrap_or(0);
            let ticked = tokio::task::spawn_blocking(move || orchestrator.tick_deadlines(now)).await;
            if let Ok(Err(error)) = ticked {
                tracing::warn!(%error, "the human deadlines could not advance");
            }
        }
    });
}
