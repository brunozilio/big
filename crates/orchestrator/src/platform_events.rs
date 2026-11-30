use domain::workflow::WorkflowEvent;
use serde_json::{Value, json};

use crate::links::{GET, UNCLAIMED};

pub const STEP_FINISHED: &str = "item.step.finished";

#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub part: String,
    pub data: Value,
}

#[derive(Debug, Clone, Copy)]
pub struct Logged {
    pub marker: &'static str,
    pub tells: fn(&WorkflowEvent) -> Option<Told>,
    pub after: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub struct PlatformEvent {
    pub name: &'static str,
    pub told: bool,
    pub logged: Option<Logged>,
}

pub type Table = &'static [PlatformEvent];

const fn launched(name: &'static str) -> PlatformEvent {
    PlatformEvent { name, told: true, logged: None }
}

const fn timed(name: &'static str) -> PlatformEvent {
    PlatformEvent { name, told: false, logged: None }
}

fn step_finished(event: &WorkflowEvent) -> Option<Told> {
    let WorkflowEvent::StepFinished { step, state, .. } = event else { return None };
    Some(Told { part: step.clone(), data: json!({ "step": step, "state": state }) })
}

pub const EVENTS: Table = &[
    PlatformEvent {
        name: STEP_FINISHED,
        told: true,
        logged: Some(Logged { marker: "step_finished", tells: step_finished, after: &[GET, UNCLAIMED] }),
    },
    launched(crate::factory::ESCAPED),
    launched(crate::factory::RECURRING),
    timed(crate::schedules::KIND),
];

pub fn logged(table: Table, kind: &str) -> Option<(&'static str, &'static Logged)> {
    table.iter().find(|event| event.name == kind).and_then(|event| Some((event.name, event.logged.as_ref()?)))
}

pub fn untold(table: Table, kind: &str) -> bool {
    table.iter().any(|event| event.name == kind && !event.told)
}

pub fn names(table: Table) -> impl Iterator<Item = &'static str> {
    table.iter().map(|event| event.name)
}

#[cfg(test)]
mod tests {
    use domain::workflow::StepState;

    use super::*;

    #[test]
    fn the_marker_of_an_event_is_how_the_log_writes_it() {
        let finished = WorkflowEvent::StepFinished {
            step: "s".into(),
            branch: None,
            state: StepState::Passed,
            output: Value::Null,
        };
        let (_, logged) = logged(EVENTS, STEP_FINISHED).expect("logged");
        assert!((logged.tells)(&finished).is_some());
        assert_eq!(serde_json::to_value(&finished).expect("json")["type"], logged.marker);
    }
}
