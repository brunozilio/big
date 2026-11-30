mod interpret;
mod starters;

pub use interpret::{Interpreted, Understood, interprets, interprets_in, understood, understood_in};
pub use starters::{Starter, starters, starters_in};

use domain::routine::{Routine, SCHEMA_VERSION, Status, Target};
use serde::Deserialize;
use serde_json::Value;
use store::Revision;

use crate::api::Orchestrator;
use crate::error::Result;
use crate::schedules::Cron;
use crate::shared::now_ms;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Draft {
    pub title: String,
    pub workflow: String,
    pub input: Value,
    pub cron: String,
    pub zone: String,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub application: Option<String>,
    pub business_days: bool,
    pub calendar: Option<String>,
    pub starter: Option<String>,
    pub owner: Option<String>,
    pub target: Option<Target>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Person(String),
    Workflow(String),
    Cron(String),
    Zone(String),
    Window,
    Application(String),
    Missing,
    Stale(u32),
    Closed(Status),
}

pub type Checked<T> = std::result::Result<T, Refused>;

fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

impl Orchestrator {
    fn checked(&self, owner: &str, draft: &Draft) -> Result<Checked<()>> {
        let named = draft.owner.iter().chain(draft.target.iter().map(|target| &target.person));
        if let Some(other) = named.map(|person| person.trim()).find(|person| *person != owner) {
            return Ok(Err(Refused::Person(other.to_owned())));
        }
        if let Err(error) = Cron::parse(&draft.cron) {
            return Ok(Err(Refused::Cron(error)));
        }
        if draft.zone.trim().is_empty() || jiff::tz::TimeZone::get(draft.zone.trim()).is_err() {
            return Ok(Err(Refused::Zone(draft.zone.clone())));
        }
        if let (Some(from), Some(until)) = (draft.from, draft.until)
            && until < from
        {
            return Ok(Err(Refused::Window));
        }
        let chosen = draft.application.clone().or_else(|| draft.target.as_ref().and_then(|target| target.application.clone()));
        let chosen = trimmed(chosen);
        let Some(within) = self.runs_in(owner, chosen.as_deref())? else {
            return Ok(Err(Refused::Application(chosen.unwrap_or_default())));
        };
        if !self.workflows_within(&within).contains(&draft.workflow) {
            return Ok(Err(Refused::Workflow(draft.workflow.clone())));
        }
        Ok(Ok(()))
    }

    fn routine_of(id: &str, owner: &str, draft: Draft) -> Routine {
        let now = now_ms();
        Routine {
            schema_version: SCHEMA_VERSION,
            id: id.to_owned(),
            version: 1,
            status: Status::Active,
            owner: owner.to_owned(),
            title: draft.title.trim().to_owned(),
            workflow: draft.workflow,
            input: if draft.input.is_object() { draft.input } else { Value::Object(serde_json::Map::new()) },
            cron: draft.cron.split_whitespace().collect::<Vec<_>>().join(" "),
            zone: draft.zone.trim().to_owned(),
            from: draft.from,
            until: draft.until,
            target: Target {
                person: owner.to_owned(),
                application: trimmed(draft.application.or(draft.target.and_then(|target| target.application))),
            },
            business_days: draft.business_days,
            calendar: trimmed(draft.calendar),
            starter: trimmed(draft.starter),
            reason: None,
            created: now,
            at: now,
        }
    }

    pub fn create_routine(&self, owner: &str, draft: Draft) -> Result<Checked<Routine>> {
        if let Err(refused) = self.checked(owner, &draft)? {
            return Ok(Err(refused));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        Ok(Ok(self.shared.store.create_routine(&Self::routine_of(&id, owner, draft))?))
    }

    pub fn revise_routine(&self, id: &str, expected: u32, draft: Draft) -> Result<Checked<Routine>> {
        let Some(found) = self.shared.store.routine(id)? else { return Ok(Err(Refused::Missing)) };
        if let Err(refused) = self.checked(&found.owner, &draft)? {
            return Ok(Err(refused));
        }
        let next = Self::routine_of(id, &found.owner, draft);
        Ok(match self.shared.store.revise_routine(expected, &next)? {
            Revision::Done(routine) => Ok(*routine),
            Revision::Missing => Err(Refused::Missing),
            Revision::Stale { current } => Err(Refused::Stale(current)),
            Revision::Closed(status) => Err(Refused::Closed(status)),
        })
    }

    pub fn cancel_routine(&self, id: &str) -> Result<Option<Routine>> {
        Ok(self.shared.store.cancel_routine(id)?)
    }

    pub fn routine(&self, id: &str) -> Result<Option<Routine>> {
        Ok(self.shared.store.routine(id)?)
    }

    pub fn routines_of(&self, owner: Option<&str>) -> Result<Vec<Routine>> {
        Ok(match owner {
            Some(owner) => self.shared.store.routines_of(owner)?,
            None => self.shared.store.routines()?,
        })
    }

    pub fn routine_starters(&self, language: domain::Language) -> Vec<Starter> {
        let known = self.workflows();
        starters(language).into_iter().filter(|starter| known.contains(&starter.workflow)).collect()
    }

    pub fn routine_versions(&self, id: &str) -> Result<Vec<Routine>> {
        Ok(self.shared.store.routine_versions(id)?)
    }
}

#[cfg(test)]
mod tests;
