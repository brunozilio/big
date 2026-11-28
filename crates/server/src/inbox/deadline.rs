use domain::workflow::{Assignee, Deadline, Mark, WorkItem};
use serde_json::{Value, json};

use crate::marks::iso;

fn at(millis: u64) -> String {
    iso(i64::try_from(millis).unwrap_or(i64::MAX))
}

fn mark(mark: &Mark) -> Value {
    match mark {
        Mark::Notified { at: when, to, reminder } => json!({
            "kind": "notified",
            "at": at(*when),
            "to": to.as_ref().map(Assignee::shown),
            "reminder": reminder,
        }),
        Mark::Acked { at: when, by } => json!({ "kind": "acked", "at": at(*when), "by": by }),
        Mark::Escalated { at: when, to } => json!({ "kind": "escalated", "at": at(*when), "to": to.shown() }),
        Mark::Expired { at: when } => json!({ "kind": "expired", "at": at(*when) }),
    }
}

fn shown(deadline: &Deadline) -> Value {
    json!({
        "due": at(deadline.due),
        "level": deadline.level,
        "acked": deadline.acked,
        "history": deadline.history.iter().map(mark).collect::<Vec<_>>(),
    })
}

pub fn of_step(item: &WorkItem, step: &str) -> Option<Value> {
    let open = |deadline: &Deadline| {
        let entry = item.effects.get(&deadline.effect);
        entry.is_some_and(|entry| entry.outcome.is_none() && entry.request.key.step == step)
    };
    item.deadlines.values().find(|deadline| open(deadline)).map(shown)
}
