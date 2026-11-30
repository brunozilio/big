use connectors::catalog::namespace;
use connectors::{Connectors, ExternalEvent};
use serde_json::{Value, json};

use crate::activation::Script;
use crate::matching::event_matches;
use crate::platform_events::{EVENTS, Table, names, untold};
use crate::schedules;

pub const SOURCES: (&str, &str) = (content::declarations::EVENT_SOURCES, "SOURCES");

pub fn source_of(connectors: &Connectors, event: &ExternalEvent) -> String {
    let declared = event.names().into_iter().find_map(|name| connectors.event(name)).map(|spec| spec.source.clone());
    if let Some(source) = declared.filter(|source| !source.is_empty()) {
        return source;
    }
    let sources = content::value(SOURCES.0, SOURCES.1).unwrap_or_default();
    let spaces = event.names().into_iter().map(namespace).chain([event.capability.as_str()]);
    let found = spaces.into_iter().find_map(|space| sources[space].as_str());
    found.unwrap_or(event.capability.as_str()).to_owned()
}

pub fn platform() -> Vec<Value> {
    names(EVENTS).map(|name| json!({ "name": name, "namespace": namespace(name) })).collect()
}

pub fn checked(connectors: &Connectors, platform: Table, described: &Value, workflow: &str) -> Result<(), String> {
    for shape in described["workflows"].as_array().into_iter().flatten() {
        for trigger in shape["triggers"].as_array().into_iter().flatten() {
            let kind = trigger["kind"].as_str().unwrap_or_default();
            let named = |why: String| format!("workflows/{workflow}: {why}");
            let checked = decidable(platform, kind, trigger).and_then(|()| known(connectors, platform, kind, workflow));
            checked.map_err(named)?;
            if kind == schedules::KIND {
                schedules::Options::read(&trigger["filter"]).map_err(|why| named(format!("on('{kind}'): {why}")))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn decidable(platform: Table, kind: &str, trigger: &Value) -> Result<(), String> {
    if trigger["when"] == true && untold(platform, kind) {
        return Err(format!("on('{kind}') takes no when: it fires without an event to decide on"));
    }
    Ok(())
}

pub struct Fired {
    pub workflow: String,
    pub trigger: Value,
}

pub fn fired(script: &Script, workflow: &str, names: &[&str], event: &Value) -> Option<Value> {
    let decided = |at: usize, trigger: &Value| {
        script.fires(at, event).unwrap_or_else(|error| {
            let (kind, name) = (trigger["kind"].as_str(), trigger["name"].as_str());
            tracing::warn!(workflow, kind, name, %error, "a trigger could not decide on an event; it does not fire");
            false
        })
    };
    let triggers = script.shape()["triggers"].as_array()?;
    let named = |trigger: &Value| trigger["kind"].as_str().is_some_and(|kind| names.contains(&kind));
    let found = triggers
        .iter()
        .enumerate()
        .find(|(at, trigger)| named(trigger) && event_matches(&trigger["filter"], event) && decided(*at, trigger));
    found.map(|(_, trigger)| trigger.clone())
}

const TYPO: usize = 2;
const NAMESPACE_TYPO: usize = 1;

fn typo_of<'a>(kind: &str, platform: Table, connectors: &'a Connectors) -> Option<&'a str> {
    let declared = connectors.declared().flat_map(|spec| {
        std::iter::once((spec.name.as_str(), spec.name.as_str()))
            .chain(spec.aliases.iter().map(|alias| (alias.as_str(), alias.as_str())))
    });
    typo_among(kind, names(platform).map(|name| (name, name)).chain(declared))
}

fn typo_among<'a>(kind: &str, named: impl Iterator<Item = (&'a str, &'a str)>) -> Option<&'a str> {
    let close = |(name, _): &(&str, &str)| {
        domain::command::distance(kind, name) <= TYPO
            && domain::command::distance(namespace(kind), namespace(name)) <= NAMESPACE_TYPO
    };
    let found: Vec<(&str, &str)> = named.filter(close).collect();
    let nearest = domain::command::nearest(kind, found.iter().map(|(name, _)| *name))?;
    found.iter().find(|(name, _)| *name == nearest).map(|(_, suggested)| *suggested)
}

fn known(connectors: &Connectors, platform: Table, kind: &str, workflow: &str) -> Result<(), String> {
    if names(platform).any(|name| name == kind) || connectors.declared().any(|spec| spec.answers(kind)) {
        return Ok(());
    }
    match typo_of(kind, platform, connectors) {
        Some(closest) => Err(format!("on('{kind}'): no connector declares this event; the closest is {closest}")),
        None => {
            tracing::warn!(workflow, kind, "no loaded connector declares this event; it fires only if one sends it");
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn named() -> Vec<(&'static str, &'static str)> {
        vec![
            ("forge.bid.merged", "forge.bid.merged"),
            ("code.bid.merged", "code.bid.merged"),
            ("board.issue.created", "board.issue.created"),
            ("desk.issue.created", "desk.issue.created"),
        ]
    }

    #[test]
    fn only_a_near_miss_of_a_declared_name_is_a_typo() {
        assert_eq!(typo_among("board.issue.creatd", named().into_iter()), Some("board.issue.created"));
        assert_eq!(typo_among("baord.issue.created", named().into_iter()), Some("board.issue.created"));
        assert_eq!(typo_among("desk.issue.creatd", named().into_iter()), Some("desk.issue.created"));
        assert_eq!(typo_among("depot.mr.merged", named().into_iter()), None);
        assert_eq!(typo_among("depot.bid.merged", named().into_iter()), None);
        assert_eq!(typo_among("board.sprint.started", named().into_iter()), None);
        assert_eq!(typo_among("billing.invoice.paid", named().into_iter()), None);
    }
}
