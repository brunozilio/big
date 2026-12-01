use std::sync::Arc;

use domain::effect::{EffectOutcome, IdempotencyKey};
use domain::workflow::{Ending, ItemId, WorkItem, WorkflowEvent};

use crate::error::Result;
use store::Store;
use crate::ledger::Ledger;
use crate::protocol::{CHILD, Command, kind_of};
use crate::shared::{Shared, resolution};

pub fn child_id(parent: &ItemId, key: &IdempotencyKey) -> ItemId {
    ItemId::from(format!("{parent}-{}-{}", key.seq, key.attempt))
}

fn child_owner(shared: &Arc<Shared>, parent: &WorkItem, workflow: &str) -> Result<String> {
    let parent_owner = crate::owners::of(&shared.store, parent);
    owner_of_child(&shared.store, &parent_owner, workflow)
}

pub fn owner_of_child(store: &Store, parent_owner: &str, workflow: &str) -> Result<String> {
    let owner = crate::owners::workflow_identity(store, workflow, parent_owner)?;
    if owner == parent_owner {
        return Ok(owner);
    }
    let account = store.service_owner(&owner)?.unwrap_or_default();
    if store.reach_of(parent_owner)?.contains(&account) {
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
        shared.create(&id, &[created])?;
    }
    shared.append_if(parent, |state| {
        let known = state.children.iter().any(|link| link.id == id);
        (!known).then(|| vec![WorkflowEvent::ChildStarted { child: id.clone(), workflow: workflow.clone() }])
    })?;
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
        shared.append_if(parent, |state| {
            let linked = state.children.iter().any(|link| link.id == child && !link.finished);
            let finished =
                linked.then(|| WorkflowEvent::ChildFinished { child: child.clone(), output: output.clone() });
            let resolved = resolution(state, &key, outcome.clone()).unwrap_or_default();
            let events: Vec<WorkflowEvent> = finished.into_iter().chain(resolved).collect();
            (!events.is_empty()).then_some(events)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use domain::tenancy::GroupRole;
    use store::Store;

    use super::*;

    #[test]
    fn a_child_of_a_person_runs_as_that_person_and_a_child_of_another_group_is_refused() {
        let store = Store::in_memory(100).expect("store");
        store.create_group("a", "A").expect("a");
        store.create_group("b", "B").expect("b");
        store.set_member("a", &domain::principal::UserId("ana".into()), GroupRole::Member).expect("ana");
        store.set_service_owner("service:workflow:compra", "group:b").expect("compra belongs to b");
        assert_eq!(owner_of_child(&store, "ana", "entrega").expect("personal"), "ana");
        let refused = owner_of_child(&store, "ana", "compra");
        assert!(matches!(refused, Err(crate::error::Error::Script(_))), "{refused:?}");
    }

    #[test]
    fn a_child_is_allowed_once_the_owning_group_grants_the_caller_group() {
        let store = Store::in_memory(100).expect("store");
        store.create_group("a", "A").expect("a");
        store.create_group("b", "B").expect("b");
        store.set_service_owner("service:workflow:compra", "group:b").expect("compra belongs to b");
        store.set_service_owner("service:workflow:entrega", "group:a").expect("entrega belongs to a");
        assert!(owner_of_child(&store, "service:workflow:entrega", "compra").is_err());
        store.grant("group:b", "group:a").expect("b grants a");
        assert_eq!(
            owner_of_child(&store, "service:workflow:entrega", "compra").expect("granted"),
            "service:workflow:compra"
        );
    }
}
