use domain::workflow::ItemId;
use domain::principal::UserId;
use domain::routing_rules::Who;
use domain::tenancy::Owner;
use store::Store;
use store::ownership::APPLICATION;

pub fn of_owner(store: &Store, owner: &str) -> Who {
    match Owner::parse(owner) {
        Some(Owner::Team(team)) => Who { person: None, teams: vec![team] },
        Some(Owner::Org) => Who::default(),
        Some(Owner::Service(_)) => match store.service_owner(owner) {
            Ok(Some(held)) if held != owner => of_owner(store, &held),
            _ => Who::default(),
        },
        None => {
            let teams = store.memberships_of(&UserId(owner.to_owned())).unwrap_or_default();
            Who { person: Some(owner.to_owned()), teams: teams.into_iter().map(|membership| membership.team).collect() }
        }
    }
}

fn team_of(store: &Store, application: &str) -> Option<String> {
    let owner = store.recorded_owner(APPLICATION, application).ok().flatten()?;
    match Owner::parse(&owner) {
        Some(Owner::Team(team)) => Some(team),
        _ => None,
    }
}

pub fn for_work(store: &Store, requester: &str, application: Option<&str>) -> Who {
    match application.and_then(|application| team_of(store, application)) {
        Some(team) => Who { person: None, teams: vec![team] },
        None => of_owner(store, requester),
    }
}

pub fn of_run(store: &Store, owner: Option<&str>, item: Option<&str>) -> Who {
    let found = item.and_then(|item| store.item(&ItemId::from(item)).ok().flatten());
    match found {
        Some(item) => {
            let requester = crate::owners::of(store, &item);
            for_work(store, &requester, crate::application::id_of(&item.input).as_deref())
        }
        None => owner.map(|owner| of_owner(store, owner)).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use domain::tenancy::TeamRole;

    use super::*;

    #[test]
    fn work_of_a_team_s_application_runs_under_that_team_and_otherwise_under_the_requester() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_team("a", "A").expect("team");
        store.create_team("b", "B").expect("team");
        store.set_member("b", &ana, TeamRole::Member).expect("member");
        store.set_owner(APPLICATION, "shop", "team:a").expect("owned");
        store.set_owner(APPLICATION, "site", "org").expect("owned");
        assert_eq!(for_work(&store, "ana", Some("shop")), Who { person: None, teams: vec!["a".into()] });
        let own = Who { person: Some("ana".into()), teams: vec!["b".into()] };
        assert_eq!(for_work(&store, "ana", Some("site")), own);
        assert_eq!(for_work(&store, "ana", None), own);
        assert_eq!(of_owner(&store, "team:a"), Who { person: None, teams: vec!["a".into()] });
        assert_eq!(of_owner(&store, "org"), Who::default());
    }
}
