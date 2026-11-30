use std::collections::HashMap;

use domain::calendar::Calendar;
use domain::principal::OWNER_FIELD;
use domain::routine::{KIND, Routine, Status};
use domain::workflow::WorkItem;
use jiff::Zoned;
use serde_json::{Value, json};

use super::{Cron, latest};
use crate::api::Orchestrator;
use crate::error::Result;

pub type Calendars = HashMap<(String, String), Calendar>;

#[derive(Debug, Clone, PartialEq)]
pub enum Due {
    Fire(Zoned),
    Wait,
    Close(Status, String),
}

pub fn calendar_of(routine: &Routine) -> Option<String> {
    let configured = brand::routines::CALENDAR.trim();
    let named = routine.calendar.as_deref().map(str::trim).filter(|name| !name.is_empty());
    let skips = routine.business_days || named.is_some();
    skips.then(|| named.unwrap_or(configured).to_owned()).filter(|name| !name.is_empty())
}

fn millis(at: &Zoned) -> i64 {
    at.timestamp().as_millisecond()
}

const CREATOR: &str = "creator";

const RESERVED: [&str; 12] = [
    "application",
    OWNER_FIELD,
    CREATOR,
    "schedule",
    KIND,
    "sources",
    "attachments",
    "git",
    "generation",
    "factory",
    "event",
    crate::application::TARGETED,
];

pub fn subject_of(routine: &Routine, slot: &Zoned) -> String {
    format!("{KIND}:{}:{}", routine.id, slot.timestamp())
}

fn business(routine: &Routine, calendars: &Calendars, slot: &Zoned) -> Option<bool> {
    if !routine.business_days && routine.calendar.is_none() {
        return Some(true);
    }
    let calendar = match calendar_of(routine) {
        Some(name) => calendars.get(&(routine.target.person.clone(), name))?.clone(),
        None => Calendar::default(),
    };
    Some(calendar.is_business_day(slot.date()))
}

impl Orchestrator {
    pub fn due(&self, routine: &Routine, now: &Zoned, calendars: &Calendars) -> Due {
        if routine.expired(millis(now)) {
            return Due::Close(Status::Fulfilled, "the routine reached the end of its window".to_owned());
        }
        let cron = match Cron::parse(&routine.cron) {
            Ok(cron) => cron,
            Err(error) => return Due::Close(Status::Failed, error),
        };
        let Ok(zoned) = now.in_tz(&routine.zone) else {
            return Due::Close(Status::Failed, format!("{} is not a time zone", routine.zone));
        };
        let Some(slot) = latest(&cron, &zoned, self.shared.config.schedules.window) else { return Due::Wait };
        let at = millis(&slot);
        if at < routine.created || !routine.in_force(at) {
            return Due::Wait;
        }
        match business(routine, calendars, &slot) {
            Some(true) => self.allowed(routine).unwrap_or(Due::Fire(slot)),
            Some(false) => Due::Wait,
            None => {
                tracing::warn!(routine = %routine.id, "the holiday calendar of the routine is not available yet");
                Due::Wait
            }
        }
    }

    fn allowed(&self, routine: &Routine) -> Option<Due> {
        let person = &routine.target.person;
        match (self.shared.config.may_run)(person) {
            Some(true) => {}
            Some(false) => {
                return Some(Due::Close(Status::Failed, "its person may no longer run workflows".to_owned()));
            }
            None => return Some(Due::Wait),
        }
        match self.runs_in(person, routine.target.application.as_deref()) {
            Err(error) => {
                tracing::warn!(routine = %routine.id, %error, "what the person of the routine reaches could not be read");
                Some(Due::Wait)
            }
            Ok(None) => {
                let id = routine.target.application.as_deref().unwrap_or_default();
                Some(Due::Close(Status::Failed, format!("there is no application named {id}")))
            }
            Ok(Some(within)) if !self.workflows_within(&within).contains(&routine.workflow) => {
                Some(Due::Close(Status::Failed, format!("there is no workflow named {}", routine.workflow)))
            }
            Ok(Some(_)) => None,
        }
    }

    pub(crate) fn runs_in(&self, person: &str, application: Option<&str>) -> Result<Option<Value>> {
        let Some(id) = application else { return Ok(Some(json!({}))) };
        let reached = self.shared.store.owned_ids(store::ownership::APPLICATION, person)?.contains(id);
        let found = if reached { self.shared.store.application(id)? } else { None };
        Ok(found.map(|found| json!({ "application": crate::provenance::snapshot(&self.shared.store, &found) })))
    }

    fn routine_input(&self, routine: &Routine, slot: &Zoned) -> Result<Option<Value>> {
        let subject = subject_of(routine, slot);
        let day = slot.strftime("%Y-%m-%d").to_string();
        let mut input = if routine.input.is_object() { routine.input.clone() } else { json!({}) };
        if let Some(fields) = input.as_object_mut() {
            fields.retain(|name, _| !RESERVED.contains(&name.as_str()));
        }
        let named = Some(routine.title.trim()).filter(|title| !title.is_empty()).unwrap_or(&routine.workflow);
        input["title"] = json!(format!("{named} · {day}"));
        input[CREATOR] = json!(routine.target.person);
        input["schedule"] = json!({
            "subject": subject, "cron": routine.cron, "zone": routine.zone,
            "slot": slot.timestamp().to_string(), "day": day,
        });
        input[KIND] = json!({ "id": routine.id, "version": routine.version });
        input["sources"] = json!([{ "kind": KIND, "subject": subject }]);
        if input.get("language").is_none_or(Value::is_null) {
            input["language"] = json!(self.shared.store.language_for(&routine.target.person)?.code());
        }
        if let Some(id) = &routine.target.application {
            let Some(within) = self.runs_in(&routine.target.person, Some(id))? else { return Ok(None) };
            input["application"] = within["application"].clone();
        }
        Ok(Some(input))
    }

    fn fire(&self, routine: &Routine, slot: &Zoned) -> Result<bool> {
        let Some(input) = self.routine_input(routine, slot)? else {
            let id = routine.target.application.as_deref().unwrap_or_default();
            let reason = format!("there is no application named {id}");
            self.shared.store.close_routine(&routine.id, routine.version, Status::Failed, Some(&reason))?;
            return Ok(false);
        };
        self.create_item(&routine.workflow, input)?;
        Ok(true)
    }

    pub fn tick_routines(&self, now: &Zoned, calendars: &Calendars) -> Result<usize> {
        let routines = self.shared.store.active_routines()?;
        let mut existing: Option<Vec<WorkItem>> = None;
        let mut created = 0;
        for routine in routines {
            match self.due(&routine, now, calendars) {
                Due::Wait => {}
                Due::Close(status, reason) => {
                    tracing::info!(routine = %routine.id, status = status.as_str(), %reason, "the routine closed");
                    self.shared.store.close_routine(&routine.id, routine.version, status, Some(&reason))?;
                }
                Due::Fire(slot) => {
                    if existing.is_none() {
                        existing = Some(self.shared.store.items()?);
                    }
                    let subject = subject_of(&routine, &slot);
                    let items = existing.as_deref().unwrap_or_default();
                    if !items.iter().any(|item| item.input["schedule"]["subject"] == subject.as_str()) {
                        created += usize::from(self.fire(&routine, &slot)?);
                    }
                }
            }
        }
        Ok(created)
    }
}
