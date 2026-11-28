use std::collections::BTreeMap;

use super::assignee::Assignee;
use super::event::WorkflowEvent;
use super::item::WorkItem;
use super::sla::Deadline;
use crate::effect::IdempotencyKey;

pub fn slot(step: &str, branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("{step}@{branch}"),
        None => step.to_owned(),
    }
}

fn of(key: &IdempotencyKey) -> String {
    slot(&key.step, key.branch.as_deref())
}

pub(super) fn close(item: &mut WorkItem, step: &str, branch: Option<&str>) {
    item.deadlines.remove(&slot(step, branch));
}

pub(super) fn escalated(deadlines: &BTreeMap<String, Deadline>, key: &IdempotencyKey) -> Option<Assignee> {
    deadlines.get(&of(key)).and_then(|deadline| deadline.assign.clone())
}

fn watched<'a>(item: &'a mut WorkItem, key: &IdempotencyKey) -> Option<&'a mut Deadline> {
    let effect = key.to_string();
    item.deadlines.get_mut(&of(key)).filter(|deadline| deadline.effect == effect)
}

pub(super) fn apply(item: &mut WorkItem, event: &WorkflowEvent) {
    match event {
        WorkflowEvent::Notified { key, at, to, due: Some(due), remind } => {
            let deadline = item.deadlines.entry(of(key)).or_default();
            deadline.effect = key.to_string();
            deadline.notified(*at, to.as_ref(), Some((*due, remind)));
        }
        WorkflowEvent::Notified { key, at, to, due: None, .. } => {
            if let Some(deadline) = watched(item, key) {
                deadline.notified(*at, to.as_ref(), None);
            }
        }
        WorkflowEvent::Acked { key, at, by } => {
            if let Some(deadline) = watched(item, key) {
                deadline.acked(*at, by);
            }
        }
        WorkflowEvent::Escalated { key, at, to, due, remind } => {
            if let Some(deadline) = watched(item, key) {
                deadline.escalated(*at, to, (*due, remind));
                if let Some(run) = item.steps.iter_mut().find(|run| run.is(&key.step, key.branch.as_deref())) {
                    run.assign = Some(to.clone());
                }
            }
        }
        WorkflowEvent::Expired { key, at } => {
            if let Some(deadline) = watched(item, key) {
                deadline.expired(*at);
            }
        }
        _ => {}
    }
}
