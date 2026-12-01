use std::sync::Arc;
use std::time::Duration;

use domain::calendar::Calendar;
use domain::effect::{Effect, EffectOutcome, IdempotencyKey};
use domain::safety::permission::AskOutcome;
use domain::workflow::{Assignee, BusinessHours, Deadline, Due, ItemId, Sla, WorkItem, WorkflowEvent, slot};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::api::Orchestrator;
use crate::error::Result;
use crate::events::Wake;
use crate::shared::{Shared, now_ms, resolution};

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
            zone: zone(brand::workflow::SLA_ZONE.get()).unwrap_or(TimeZone::UTC),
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
type Watched = (IdempotencyKey, Sla, Option<Assignee>);

fn waiting(item: &WorkItem, effect: &str) -> Option<Watched> {
    let entry = item.effects.get(effect).filter(|entry| entry.outcome.is_none())?;
    let Effect::WaitHuman { sla: Some(sla), assign, .. } = &entry.request.effect else { return None };
    let run = item.step(&entry.request.key.step, entry.request.key.branch.as_deref());
    let current = run.and_then(|run| run.assign.clone()).or_else(|| assign.clone());
    Some((entry.request.key.clone(), sla.clone(), current))
}

fn open(item: &WorkItem, deadline: &Deadline) -> Option<Watched> {
    if deadline.expired { None } else { waiting(item, &deadline.effect) }
}

fn deadline_of<'a>(item: &'a WorkItem, key: &IdempotencyKey) -> Option<&'a Deadline> {
    item.deadlines.get(&slot(&key.step, key.branch.as_deref()))
}

fn millis_now() -> u64 {
    u64::try_from(now_ms()).unwrap_or(0)
}

pub fn receipt(shared: &Shared, item: &ItemId, key: &IdempotencyKey, by: &str) -> Result<()> {
    let at = millis_now();
    shared.append_if(item, |state| {
        let deadline = deadline_of(state, key).filter(|deadline| !deadline.acked && deadline.effect == key.to_string())?;
        let (key, _, _) = open(state, deadline)?;
        Some(vec![WorkflowEvent::Acked { key, at, by: by.to_owned() }])
    })?;
    Ok(())
}

pub fn answered(shared: &Shared, item: &ItemId, key: &IdempotencyKey) -> Result<()> {
    shared.append_if(item, |state| {
        let lapsed = deadline_of(state, key).is_some_and(|deadline| deadline.expired);
        let reason = state.impediment.as_ref().and_then(|found| found.reason.as_deref());
        (lapsed && crate::texts::is_waiting_answer(reason))
            .then(|| vec![WorkflowEvent::ImpedimentSet { on: false, reason: None }])
    })?;
    Ok(())
}

fn delivered(shared: &Shared, state: &WorkItem, key: &IdempotencyKey, at: u64) -> Option<Vec<WorkflowEvent>> {
    let effect = key.to_string();
    let (key, sla, to) = waiting(state, &effect)?;
    let (due, remind) = match deadline_of(state, &key) {
        Some(kept) if kept.effect == effect => return None,
        Some(kept) => (kept.due, kept.reminders.clone()),
        None => sla.plan(&shared.config.deadlines.hours(sla.calendar.as_ref()), at),
    };
    Some(vec![WorkflowEvent::Notified { key, at, to, due: Some(due), remind }])
}

pub fn deliver(shared: &Shared, item: &ItemId, key: &IdempotencyKey) -> Result<()> {
    let at = millis_now();
    shared.append_if(item, |state| delivered(shared, state, key, at))?;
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

struct Tick<'a> {
    shared: &'a Shared,
    now: u64,
    reason: Option<String>,
}

impl Tick<'_> {
    fn moved(&self, state: &WorkItem, slot: &str) -> Option<Vec<WorkflowEvent>> {
        let deadline = state.deadlines.get(slot)?;
        let (key, sla, to) = open(state, deadline)?;
        let now = self.now;
        let event = match deadline.due(&sla, now)? {
            Due::Remind => WorkflowEvent::Notified { key, at: now, to, due: None, remind: Vec::new() },
            Due::Escalate(next) => {
                let (due, remind) = sla.plan(&self.shared.config.deadlines.hours(sla.calendar.as_ref()), now);
                WorkflowEvent::Escalated { key, at: now, to: next, due, remind }
            }
            Due::Expire if sla.ends => {
                let mut events = vec![WorkflowEvent::Expired { key: key.clone(), at: now }];
                events.extend(resolution(state, &key, expired(now, deadline))?);
                return Some(events);
            }
            Due::Expire => {
                let impeded = WorkflowEvent::ImpedimentSet { on: true, reason: self.reason.clone() };
                return Some(vec![WorkflowEvent::Expired { key, at: now }, impeded]);
            }
        };
        Some(vec![event])
    }

    fn item(&mut self, item: &WorkItem) -> Result<usize> {
        self.reason = Some(crate::texts::waiting_answer(crate::texts::of_item(self.shared, &item.id)).to_owned());
        let mut moved = 0;
        for slot in item.deadlines.keys() {
            let mut resolved = false;
            let advanced = self.shared.append_if(&item.id, |state| {
                let events = self.moved(state, slot)?;
                resolved = events.iter().any(|event| matches!(event, WorkflowEvent::EffectResolved { .. }));
                Some(events)
            })?;
            if resolved {
                self.shared.wake(&item.id, Wake::Poke);
            }
            moved += usize::from(advanced);
        }
        Ok(moved)
    }
}

fn watched(item: &WorkItem) -> bool {
    !item.is_ended() && item.deadlines.values().any(|deadline| open(item, deadline).is_some())
}

impl Orchestrator {
    pub fn tick_deadlines(&self, now: u64) -> Result<usize> {
        let mut tick = Tick { shared: &self.shared, now, reason: None };
        let mut moved = 0;
        for item in self.shared.store.active_items()?.iter().filter(|item| watched(item)) {
            match tick.item(item) {
                Ok(count) => moved += count,
                Err(error) => tracing::warn!(%error, item = %item.id, "a human deadline could not advance"),
            }
        }
        Ok(moved)
    }

    pub fn acknowledge(&self, item: &ItemId, step: &str, by: &str) -> Result<bool> {
        let at = millis_now();
        self.shared.append_if(item, |state| {
            let unacked = state.deadlines.values().filter(|deadline| !deadline.acked);
            let (key, _, _) =
                unacked.filter_map(|deadline| open(state, deadline)).find(|(key, _, _)| key.step == step)?;
            Some(vec![WorkflowEvent::Acked { key, at, by: by.to_owned() }])
        })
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
            let orchestrator = Orchestrator::of(Arc::clone(&shared));
            let now = millis_now();
            let work = async {
                let fence = store::fence::current();
                let tick = move || orchestrator.tick_deadlines(now);
                tokio::task::spawn_blocking(move || store::fence::inside(fence, tick)).await
            };
            let ticked = sync::alone(&shared.store, shared.config.servers.as_ref(), "deadlines", work).await;
            if let Some(Ok(Err(error))) = ticked {
                tracing::warn!(%error, "the human deadlines could not advance");
            }
        }
    });
}
