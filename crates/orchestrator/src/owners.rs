use domain::principal::{LOCAL_USER, OWNER_FIELD, owner_in};
use domain::tenancy::Owner;
use domain::workflow::WorkItem;
use store::{Result, Store};

const DEEPEST: usize = 16;

pub fn of(store: &Store, item: &WorkItem) -> String {
    let mut current = item.clone();
    for _ in 0..DEEPEST {
        if current.input[OWNER_FIELD].is_string() {
            return owner_in(&current.input).to_owned();
        }
        let Some(parent) = current.parent.clone() else { break };
        match store.item(&parent) {
            Ok(Some(found)) => current = found,
            _ => break,
        }
    }
    LOCAL_USER.to_owned()
}

pub fn workflow_identity(store: &Store, workflow: &str, creator: &str) -> Result<String> {
    let key = account_key("workflow", workflow);
    let held = store.ensure_service_owner(&key, creator)?;
    Ok(if is_shared(&held) { key } else { creator.to_owned() })
}

pub fn agent_identity(store: &Store, item_owner: &str, agent: &str) -> Result<String> {
    if !matches!(Owner::parse(item_owner), Some(Owner::Service(_))) {
        return Ok(item_owner.to_owned());
    }
    let default = store.service_owner(item_owner)?.unwrap_or_default();
    let key = account_key("agent", agent);
    store.ensure_service_owner(&key, &default)?;
    Ok(key)
}

fn account_key(kind: &str, name: &str) -> String {
    Owner::Service(format!("{kind}:{name}")).key()
}

fn is_shared(owner: &str) -> bool {
    matches!(Owner::parse(owner), Some(Owner::Team(_) | Owner::Org))
}
