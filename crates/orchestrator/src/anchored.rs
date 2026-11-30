use connectors::{EventSpec, ExternalEvent, Shown};
use domain::workflow::WorkItem;
use serde_json::Value;

use crate::ledger::{Ledger, Read};
use crate::shared::Shared;

#[derive(Debug, Clone, PartialEq)]
pub struct Anchored {
    kind: String,
    connection: String,
    shown: Shown,
    asked: i64,
    answered: i64,
}

impl Anchored {
    fn is_about(&self, event: &Value) -> bool {
        event["kind"] == self.kind.as_str()
            && event["connection"] == self.connection.as_str()
            && self.shown.is_about(event)
    }

    fn opens_to(&self, at: i64, event: &Value) -> bool {
        if self.shown.versioned() { self.asked <= at && self.shown.precedes(event) } else { self.follows(at, event) }
    }

    fn follows(&self, at: i64, event: &Value) -> bool {
        let happened = event["at"].as_str().and_then(|at| at.parse::<jiff::Timestamp>().ok());
        self.answered <= at && happened.is_some_and(|happened| happened.as_millisecond() >= self.asked)
    }
}

fn specs<'a>(shared: &'a Shared, kind: &'a str) -> impl Iterator<Item = &'a EventSpec> {
    shared.config.connectors.declared().filter(move |spec| !spec.after.is_empty() && spec.answers(kind))
}

fn shown_by(specs: &[&EventSpec], read: &Read<'_>, connection: &str) -> Vec<Anchored> {
    let mut found = Vec::new();
    for spec in specs {
        for anchor in spec.after.iter().filter(|anchor| anchor.action == read.call.action) {
            found.extend(anchor.shown(&read.call.args, read.value).into_iter().map(|shown| Anchored {
                kind: spec.name.clone(),
                connection: connection.to_owned(),
                asked: read.asked,
                answered: read.answered,
                shown,
            }));
        }
    }
    found
}

pub fn of_wait(shared: &Shared, item: &WorkItem, ledger: &Ledger, seq: u64, kind: &str) -> Vec<Anchored> {
    let specs: Vec<&EventSpec> = specs(shared, kind).collect();
    if specs.is_empty() {
        return Vec::new();
    }
    let owner = crate::owners::of(&shared.store, item);
    let anchors = |action: &str| specs.iter().any(|spec| spec.after.iter().any(|anchor| anchor.action == action));
    let mut found = Vec::new();
    for read in ledger.reads_before(seq).iter().filter(|read| anchors(&read.call.action)) {
        if let Ok((connection, _)) = crate::effects::connection_of(shared, &owner, &item.input, read.call) {
            found.extend(shown_by(&specs, read, connection.id.as_str()));
        }
    }
    found
}

fn latest<'a>(anchors: &'a [Anchored], event: &Value) -> Option<&'a Anchored> {
    anchors.iter().rev().find(|anchor| anchor.is_about(event))
}

pub fn outdated(anchors: &[Anchored], event: &Value) -> bool {
    latest(anchors, event).is_some_and(|anchor| anchor.shown.outdates(event))
}

pub fn still_new(anchors: &[Anchored], (at, event): &(i64, Value)) -> bool {
    latest(anchors, event).is_none_or(|anchor| anchor.opens_to(*at, event))
}

pub fn kept_since(shared: &Shared, anchors: &[Anchored]) -> crate::error::Result<Vec<(i64, Value)>> {
    let Some(since) = anchors.iter().map(|anchor| anchor.asked).min() else { return Ok(Vec::new()) };
    let mut kinds: Vec<&str> = anchors.iter().map(|anchor| anchor.kind.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let mut found = Vec::new();
    for kind in kinds {
        let kept = shared.store.kept_events_since(kind, since)?;
        found.extend(
            kept.into_iter()
                .filter(|(at, event)| latest(anchors, event).is_some_and(|anchor| anchor.opens_to(*at, event))),
        );
    }
    Ok(found)
}

pub fn keep(shared: &Shared, event: &ExternalEvent, value: &Value) -> crate::error::Result<()> {
    if specs(shared, &event.kind).next().is_none() {
        return Ok(());
    }
    let kept =
        store::KeptEvent { connection: event.connection.as_str(), id: &event.id, kind: &event.kind, event: value };
    shared.store.keep_event(&kept)?;
    Ok(())
}
