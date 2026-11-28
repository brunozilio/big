use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::assignee::Assignee;
use super::event::WorkflowEvent;
use super::item::WorkItem;
use super::business_hours::BusinessHours;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sla {
    pub within: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remind: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub escalate: Vec<Assignee>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ends: bool,
}

impl Sla {
    pub fn read(value: &Value) -> Option<Sla> {
        let within = value["within"].as_u64().filter(|within| *within > 0)?;
        let mut remind: Vec<u64> = value["remind"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter(|after| *after > 0 && *after < within)
            .collect();
        remind.sort_unstable();
        remind.dedup();
        let escalate = value["escalate"].as_array().into_iter().flatten().filter_map(Assignee::read).collect();
        let calendar = value["calendar"].is_object().then(|| value["calendar"].clone());
        Some(Sla { within, remind, escalate, calendar, ends: value["ends"].as_bool().unwrap_or(false) })
    }

    pub fn plan(&self, hours: &BusinessHours, from: u64) -> (u64, Vec<u64>) {
        let due = hours.after(from, self.within);
        (due, self.remind.iter().map(|after| hours.after(from, *after)).collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mark {
    Notified {
        at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Assignee>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reminder: bool,
    },
    Acked {
        at: u64,
        by: String,
    },
    Escalated {
        at: u64,
        to: Assignee,
    },
    Expired {
        at: u64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deadline {
    pub level: usize,
    pub due: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reminders: Vec<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    #[serde(default)]
    pub history: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Due {
    Remind,
    Escalate(Assignee),
    Expire,
}

impl Deadline {
    pub fn due(&self, sla: &Sla, now: u64) -> Option<Due> {
        if self.expired {
            return None;
        }
        if now >= self.due {
            return Some(sla.escalate.get(self.level).map_or(Due::Expire, |next| Due::Escalate(next.clone())));
        }
        self.reminders.iter().any(|at| *at <= now).then_some(Due::Remind)
    }

    pub(super) fn notified(&mut self, at: u64, to: Option<&Assignee>, plan: Option<(u64, &[u64])>) {
        match plan {
            Some((due, reminders)) => {
                self.due = due;
                reminders.clone_into(&mut self.reminders);
            }
            None => self.reminders.retain(|when| *when > at),
        }
        self.history.push(Mark::Notified { at, to: to.cloned(), reminder: plan.is_none() });
    }

    pub(super) fn escalated(&mut self, at: u64, to: &Assignee, (due, reminders): (u64, &[u64])) {
        self.level += 1;
        self.due = due;
        reminders.clone_into(&mut self.reminders);
        self.acked = false;
        self.history.push(Mark::Escalated { at, to: to.clone() });
    }

    pub(super) fn acked(&mut self, at: u64, by: &str) {
        if !self.acked {
            self.acked = true;
            self.history.push(Mark::Acked { at, by: by.to_owned() });
        }
    }

    pub(super) fn expired(&mut self, at: u64) {
        self.reminders.clear();
        self.expired = true;
        self.history.push(Mark::Expired { at });
    }
}

pub(super) fn apply(item: &mut WorkItem, event: &WorkflowEvent) {
    match event {
        WorkflowEvent::Notified { key, at, to, due: Some(due), remind } => {
            let deadline = item.deadlines.entry(key.to_string()).or_default();
            deadline.notified(*at, to.as_ref(), Some((*due, remind)));
        }
        WorkflowEvent::Notified { key, at, to, due: None, .. } => {
            if let Some(deadline) = item.deadlines.get_mut(&key.to_string()) {
                deadline.notified(*at, to.as_ref(), None);
            }
        }
        WorkflowEvent::Acked { key, at, by } => {
            if let Some(deadline) = item.deadlines.get_mut(&key.to_string()) {
                deadline.acked(*at, by);
            }
        }
        WorkflowEvent::Escalated { key, at, to, due, remind } => {
            if let Some(deadline) = item.deadlines.get_mut(&key.to_string()) {
                deadline.escalated(*at, to, (*due, remind));
                if let Some(run) = item.steps.iter_mut().find(|run| run.is(&key.step, key.branch.as_deref())) {
                    run.assign = Some(to.clone());
                }
            }
        }
        WorkflowEvent::Expired { key, at } => {
            if let Some(deadline) = item.deadlines.get_mut(&key.to_string()) {
                deadline.expired(*at);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const HOUR: u64 = 3_600_000;

    fn declared() -> Sla {
        Sla::read(&json!({
            "within": 24 * HOUR,
            "remind": [4 * HOUR, 0, 30 * HOUR, 4 * HOUR],
            "escalate": [{ "role": "diretor" }, { "team": "x" }],
            "calendar": { "holidays": [{ "date": "2026-12-25" }] },
        }))
        .expect("sla")
    }

    #[test]
    fn the_sla_keeps_only_the_reminders_inside_it_and_the_known_assignees() {
        let sla = declared();
        assert_eq!(sla.remind, [4 * HOUR]);
        assert_eq!(sla.escalate, [Assignee::Role("diretor".into())]);
        assert_eq!(sla.calendar, Some(json!({ "holidays": [{ "date": "2026-12-25" }] })));
        assert_eq!(Sla::read(&json!({ "within": 0 })), None);
        assert_eq!(Sla::read(&Value::Null), None);
        assert_eq!(Sla::read(&json!({ "within": 5 })).and_then(|sla| sla.calendar), None);
        assert_eq!(sla.plan(&BusinessHours::wall(), 1_000), (1_000 + 24 * HOUR, vec![1_000 + 4 * HOUR]));
    }

    #[test]
    fn the_clock_reminds_then_escalates_then_expires() {
        let sla = declared();
        let (due, reminders) = sla.plan(&BusinessHours::wall(), 0);
        let mut deadline = Deadline::default();
        deadline.notified(0, None, Some((due, &reminders)));
        assert_eq!(deadline.due(&sla, HOUR), None);
        assert_eq!(deadline.due(&sla, 4 * HOUR), Some(Due::Remind));
        deadline.notified(4 * HOUR, None, None);
        assert_eq!(deadline.due(&sla, 5 * HOUR), None);
        let next = Assignee::Role("diretor".into());
        assert_eq!(deadline.due(&sla, 24 * HOUR), Some(Due::Escalate(next.clone())));
        deadline.acked(2 * HOUR, "bia");
        deadline.acked(3 * HOUR, "bia");
        deadline.escalated(24 * HOUR, &next, (48 * HOUR, &[28 * HOUR]));
        assert!(!deadline.acked);
        assert_eq!(deadline.due(&sla, 30 * HOUR), Some(Due::Remind));
        assert_eq!(deadline.due(&sla, 48 * HOUR), Some(Due::Expire));
        deadline.expired(48 * HOUR);
        assert_eq!(deadline.due(&sla, 100 * HOUR), None, "a deadline expires once");
        let kinds: Vec<Value> = deadline.history.iter().map(|mark| json!(mark)["kind"].clone()).collect();
        assert_eq!(kinds, ["notified", "notified", "acked", "escalated", "expired"]);
        assert_eq!(
            json!(deadline.history[3]),
            json!({ "kind": "escalated", "at": 24 * HOUR, "to": { "role": "diretor" } })
        );
    }

    #[test]
    fn a_late_tick_skips_the_reminders_it_missed_and_goes_straight_to_the_deadline() {
        let sla = Sla { within: 10, remind: vec![2], ..Sla::default() };
        let mut deadline = Deadline::default();
        deadline.notified(0, None, Some((10, &[2])));
        assert_eq!(deadline.due(&sla, 50), Some(Due::Expire));
    }
}
