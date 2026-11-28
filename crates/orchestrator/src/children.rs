use std::sync::Arc;

use domain::effect::{EffectOutcome, IdempotencyKey};
use domain::workflow::{Ending, ItemId, WorkItem, WorkflowEvent};

use crate::error::Result;
use crate::ledger::Ledger;
use crate::protocol::{CHILD, Command, kind_of};
use crate::shared::Shared;

pub fn child_id(parent: &ItemId, key: &IdempotencyKey) -> ItemId {
    ItemId::from(format!("{parent}-{}-{}", key.seq, key.attempt))
}

fn child_owner(shared: &Arc<Shared>, parent: &WorkItem, workflow: &str) -> Result<String> {
    let parent_owner = crate::owners::of(&shared.store, parent);
    let owner = crate::owners::workflow_identity(&shared.store, workflow, &parent_owner)?;
    if owner == parent_owner {
        return Ok(owner);
    }
    let account = shared.store.service_owner(&owner)?.unwrap_or_default();
    if shared.store.reach_of(&parent_owner)?.contains(&account) {
        return Ok(owner);
    }
    Err(crate::error::Error::Script(format!(
        "the workflow {workflow} belongs to {account}, which the calling item cannot reach; a grant is needed to call it"
    )))
}

pub fn start(shared: &Arc<Shared>, parent: &ItemId, command: &Command, key: &IdempotencyKey) -> Result<()> {
    let id = child_id(parent, key);
    let workflow = command.text("workflow");
    if shared.store.item(&id)?.is_none() {
        let mut input = command.args["input"].clone();
        let parent_item = shared.item(parent)?;
        let application = &parent_item.input["application"];
        if !application.is_null() && (input.is_null() || input.get("application").is_none()) && !input.is_array() {
            if input.is_null() {
                input = serde_json::json!({});
            }
            if let Some(fields) = input.as_object_mut() {
                fields.insert("application".to_owned(), application.clone());
            }
        }
        let owner = child_owner(shared, &parent_item, &workflow)?;
        if let Some(fields) = input.as_object_mut() {
            fields.insert(domain::principal::OWNER_FIELD.to_owned(), serde_json::Value::String(owner));
        }
        let created = WorkflowEvent::ItemCreated {
            id: id.clone(),
            workflow: workflow.clone(),
            parent: Some(parent.clone()),
            input,
        };
        shared.append(&id, &[created])?;
    }
    if !shared.item(parent)?.children.iter().any(|link| link.id == id) {
        shared.append(parent, &[WorkflowEvent::ChildStarted { child: id.clone(), workflow }])?;
    }
    crate::runner::ensure(shared, &id);
    Ok(())
}

pub fn sweep(shared: &Shared, parent: &ItemId, ledger: &Ledger) -> Result<()> {
    let waiting: Vec<IdempotencyKey> =
        ledger.open().filter(|request| kind_of(&request.effect) == CHILD).map(|request| request.key.clone()).collect();
    for key in waiting {
        let child = child_id(parent, &key);
        let Some(Some(ending)) = shared.store.item(&child)?.map(|state| state.ending) else { continue };
        let (output, outcome) = match ending {
            Ending::Finished { output, .. } => (output.clone(), EffectOutcome::Ok { value: output }),
            Ending::Cancelled { reason } => (serde_json::json!({ "cancelled": reason }), EffectOutcome::Cancelled),
        };
        let linked = shared.item(parent)?.children.iter().any(|link| link.id == child && !link.finished);
        if linked {
            shared.append(parent, &[WorkflowEvent::ChildFinished { child, output }])?;
        }
        shared.resolve(parent, &key, outcome)?;
    }
    Ok(())
}
