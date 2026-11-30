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
    matches!(Owner::parse(owner), Some(Owner::Group(_) | Owner::Org))
}

#[cfg(test)]
mod tests {
    use domain::principal::UserId;
    use domain::tenancy::GroupRole;
    use store::Store;

    use super::*;

    #[test]
    fn a_personal_workflow_runs_as_its_creator_and_a_shared_one_as_its_account() {
        let store = Store::in_memory(100).expect("store");
        assert_eq!(workflow_identity(&store, "entrega", "ana").expect("ana"), "ana");
        assert_eq!(workflow_identity(&store, "entrega", "bia").expect("bia"), "bia", "bia is not the account's owner");
        store.set_service_owner("service:workflow:entrega", "group:a").expect("moved to a group");
        assert_eq!(workflow_identity(&store, "entrega", "bia").expect("shared"), "service:workflow:entrega");
    }

    #[test]
    fn a_shared_workflow_keeps_its_group_connections_after_its_creator_leaves_the_group() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_group("a", "A").expect("group");
        store.set_member("a", &ana, GroupRole::Lead).expect("ana leads");
        store.set_service_owner("service:workflow:entrega", "group:a").expect("account");
        store.remove_member("a", &ana).expect("ana leaves");
        let identity = workflow_identity(&store, "entrega", "ana").expect("identity");
        assert_eq!(identity, "service:workflow:entrega");
        assert!(store.memberships_of(&ana).expect("memberships").is_empty());
    }

    #[test]
    fn an_agent_of_a_shared_item_gets_its_own_account_under_the_same_owner() {
        let store = Store::in_memory(100).expect("store");
        store.set_service_owner("service:workflow:entrega", "group:a").expect("account");
        assert_eq!(agent_identity(&store, "service:workflow:entrega", "dev").expect("agent"), "service:agent:dev");
        assert_eq!(store.service_owner("service:agent:dev").expect("read"), Some("group:a".to_owned()));
        assert_eq!(agent_identity(&store, "ana", "dev").expect("personal"), "ana");
    }
}
