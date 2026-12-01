use std::collections::BTreeSet;

use domain::effect::Call;
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};

use crate::agent::Failure;
use crate::shared::Shared;
use crate::views::item_json;

pub const CAPABILITY: &str = "items";
pub const LINK: &str = "items.link";
pub const UNLINK: &str = "items.unlink";
pub const ACCEPT: &str = "items.accept";
pub const GET: &str = "items.get";
pub const UNCLAIMED: &str = "items.unclaimed";

fn failure(error: impl std::fmt::Display) -> Failure {
    Failure::permanent(error.to_string())
}

fn text<'a>(call: &'a Call, name: &str) -> Option<&'a str> {
    call.args.get(name).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn member(shared: &Shared, call: &Call) -> Result<ItemId, Failure> {
    let id = ItemId::from(text(call, "item").ok_or_else(|| Failure::permanent("the argument `item` is missing"))?);
    shared.item(&id).map_err(failure)?;
    Ok(id)
}

pub fn application_of(item: &WorkItem) -> Value {
    item.input["application"]["id"].clone()
}

fn state_name(item: &WorkItem, step: &str) -> Option<String> {
    let run = item.steps.iter().rev().find(|run| run.id == step)?;
    serde_json::to_value(run.state).ok().and_then(|value| value.as_str().map(str::to_owned))
}

pub fn summary(item: &WorkItem) -> Value {
    let mut value = item_json(item);
    let steps: Vec<Value> =
        item.steps.iter().map(|run| json!({ "id": run.id, "state": run.state, "output": run.output })).collect();
    value["steps"] = json!(steps);
    value["ended"] = json!(item.is_ended());
    value["status"] = json!(item.status);
    value
}

pub fn claimed_by_peers(all: &[WorkItem], workflow: &str) -> BTreeSet<ItemId> {
    all.iter()
        .filter(|peer| peer.workflow == workflow && !peer.is_cancelled())
        .flat_map(|peer| peer.links.iter().chain(peer.released.iter()).cloned())
        .collect()
}

pub fn unclaimed(
    me: &WorkItem,
    all: &[WorkItem],
    step: &str,
    state: &str,
    admits: &dyn Fn(&WorkItem) -> bool,
) -> Vec<ItemId> {
    let taken = claimed_by_peers(all, &me.workflow);
    all.iter()
        .filter(|other| other.id != me.id && other.workflow != me.workflow && !other.is_cancelled())
        .filter(|other| application_of(other) == application_of(me))
        .filter(|other| state_name(other, step).as_deref() == Some(state))
        .filter(|other| !taken.contains(&other.id))
        .filter(|other| admits(other))
        .map(|other| other.id.clone())
        .collect()
}

pub fn admitted(shared: &Shared, within: &Value, workflow: &str, member: &WorkItem) -> bool {
    let script = match shared.script_within(within, workflow) {
        Ok(script) => script,
        Err(error) => {
            tracing::warn!(workflow, %error, "the workflow that groups could not be read; nothing joins it");
            return false;
        }
    };
    script.admits(&summary(member)).unwrap_or_else(|error| {
        tracing::warn!(workflow, member = %member.id, %error, "the workflow could not say whether the item joins it");
        false
    })
}

pub fn call(shared: &Shared, item: &ItemId, call: &Call) -> Result<Value, Failure> {
    match call.action.as_str() {
        LINK => {
            let member = member(shared, call)?;
            let workflow = shared.item(item).map_err(failure)?.workflow;
            shared.link(item, &workflow, &member).map_err(|error| match error {
                crate::error::Error::Store(store::Error::Linked { .. }) => {
                    Failure::Class(domain::effect::ErrorClass::Conflict, error.to_string())
                }
                other => failure(other),
            })?;
            Ok(json!({ "item": member }))
        }
        UNLINK => {
            let member = member(shared, call)?;
            shared.append_open(item, &[WorkflowEvent::Unlinked { item: member.clone() }], || {}).map_err(failure)?;
            Ok(json!({ "item": member }))
        }
        ACCEPT => {
            let on = call.args["on"].as_bool().unwrap_or(true);
            shared.append_open(item, &[WorkflowEvent::Accepting { on }], || {}).map_err(failure)?;
            Ok(json!({ "on": on }))
        }
        GET => {
            let wanted = call.args["items"].as_array().cloned().unwrap_or_default();
            let found: Vec<Value> = wanted
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|id| shared.item(&ItemId::from(id)).ok())
                .map(|found| summary(&found))
                .collect();
            Ok(json!(found))
        }
        UNCLAIMED => {
            let me = shared.item(item).map_err(failure)?;
            let all = shared.store.items().map_err(failure)?;
            let step = text(call, "step").ok_or_else(|| Failure::permanent("the argument `step` is missing"))?;
            let state = text(call, "state").unwrap_or("passed");
            Ok(json!(unclaimed(&me, &all, step, state, &|other| admitted(shared, &me.input, &me.workflow, other))))
        }
        other => Err(Failure::permanent(format!("the kernel does not offer {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use domain::workflow::{ItemId, StepRun, StepState, WorkItem};
    use serde_json::json;

    use super::unclaimed;

    fn finished(id: &str, workflow: &str, lane: &str) -> WorkItem {
        let run = StepRun { id: "merge".into(), state: StepState::Passed, ..StepRun::default() };
        WorkItem {
            id: ItemId::from(id),
            workflow: workflow.into(),
            input: json!({ "application": { "id": "app" }, "lane": lane }),
            steps: vec![run],
            ..WorkItem::default()
        }
    }

    #[test]
    fn the_group_takes_only_the_finished_items_of_its_application_that_its_workflow_admits() {
        let group = WorkItem {
            id: ItemId::from("g"),
            workflow: "group".into(),
            input: json!({ "application": { "id": "app" } }),
            ..WorkItem::default()
        };
        let mut elsewhere = finished("elsewhere", "default", "kept");
        elsewhere.input["application"]["id"] = json!("other");
        let all = vec![
            group.clone(),
            finished("kept", "default", "kept"),
            finished("left", "default", "left"),
            elsewhere,
            finished("peer", "group", "kept"),
        ];
        let admits = |item: &WorkItem| item.input["lane"] == "kept";
        assert_eq!(unclaimed(&group, &all, "merge", "passed", &admits), vec![ItemId::from("kept")]);
        assert_eq!(unclaimed(&group, &all, "merge", "passed", &|_| true).len(), 2);
        assert!(unclaimed(&group, &all, "merge", "failed", &|_| true).is_empty());
    }
}
