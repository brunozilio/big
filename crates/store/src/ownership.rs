use std::collections::HashSet;

use database::args;
use domain::principal::{LOCAL_USER, UserId};
use domain::tenancy::Owner;

use crate::{ConnectionRecord, Result, Store};

pub const CONNECTION: &str = "connection";
pub const APPLICATION: &str = "application";
pub const SESSION: &str = "session";
pub const TERMINAL: &str = "terminal";
pub const COMPUTER: &str = "computer";
pub const ATTACHMENT: &str = "attachment";

impl Store {
    pub fn set_owner(&self, kind: &str, id: &str, owner: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO ownership (kind, id, owner) VALUES (?1, ?2, ?3)
                 ON CONFLICT (kind, id) DO UPDATE SET owner = excluded.owner",
                args![kind, id, owner],
            )?;
            Ok(())
        })
    }

    pub fn claim(&self, kind: &str, id: &str, owner: &str) -> Result<String> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO ownership (kind, id, owner) VALUES (?1, ?2, ?3) ON CONFLICT (kind, id) DO NOTHING",
                args![kind, id, owner],
            )?;
            let kept = conn.one("SELECT owner FROM ownership WHERE kind = ?1 AND id = ?2", args![kind, id])?;
            Ok(kept.ok_or_else(|| database::Error::decode("the claim just written is missing"))?)
        })
    }

    pub fn recorded_ids(&self, kind: &str, owner: &str) -> Result<HashSet<String>> {
        let ids: Vec<String> =
            self.read(|conn| Ok(conn.all("SELECT id FROM ownership WHERE kind = ?1 AND owner = ?2", args![kind, owner])?))?;
        Ok(ids.into_iter().collect())
    }

    pub fn recorded_owner(&self, kind: &str, id: &str) -> Result<Option<String>> {
        self.read(|conn| Ok(conn.one("SELECT owner FROM ownership WHERE kind = ?1 AND id = ?2", args![kind, id])?))
    }

    pub fn owner_of(&self, kind: &str, id: &str) -> Result<String> {
        Ok(self.recorded_owner(kind, id)?.unwrap_or_else(|| LOCAL_USER.to_owned()))
    }

    pub fn owns(&self, kind: &str, id: &str, owner: &str) -> Result<bool> {
        Ok(self.owner_of(kind, id)? == owner)
    }

    pub fn owned(&self, kind: &str) -> Result<Vec<(String, String)>> {
        self.read(|conn| {
            let rows = conn.query("SELECT id, owner FROM ownership WHERE kind = ?1", args![kind])?;
            Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<_>>()?)
        })
    }

    pub fn forget_owner(&self, kind: &str, id: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM ownership WHERE kind = ?1 AND id = ?2", args![kind, id])?;
            Ok(())
        })
    }

    pub fn connections_of(&self, owner: &str) -> Result<Vec<ConnectionRecord>> {
        let theirs = self.reach(CONNECTION, owner)?;
        Ok(self.connections()?.into_iter().filter(|record| theirs.contains(&record.id)).collect())
    }

    fn reach(&self, kind: &str, owner: &str) -> Result<OwnedIds> {
        let mut theirs = self.kept_by(kind, owner)?;
        for key in self.visible_owners(owner)? {
            if key != owner {
                theirs.mine.extend(self.kept_by(kind, &key)?.mine);
            }
        }
        Ok(theirs)
    }

    pub fn reach_of(&self, owner: &str) -> Result<Vec<String>> {
        let mut keys = vec![owner.to_owned()];
        keys.extend(self.visible_owners(owner)?);
        Ok(keys)
    }

    pub fn circle_of(&self, owner: &str) -> Result<Vec<String>> {
        let mut keys = vec![owner.to_owned()];
        keys.extend(self.own_keys(owner)?.into_iter().filter(|key| key != owner));
        Ok(keys)
    }

    fn own_keys(&self, owner: &str) -> Result<Vec<String>> {
        if matches!(Owner::parse(owner), Some(Owner::Service(_))) {
            return Ok(self.service_owner(owner)?.into_iter().collect());
        }
        let mut own = vec![owner.to_owned()];
        let groups = self.memberships_of(&UserId(owner.to_owned()))?;
        own.extend(groups.into_iter().map(|held| Owner::Group(held.group).key()));
        Ok(own)
    }

    fn visible_owners(&self, owner: &str) -> Result<Vec<String>> {
        let mut keys = self.own_keys(owner)?;
        let mut granted = Vec::new();
        for key in &keys {
            granted.extend(self.grantors_of(key)?);
        }
        keys.extend(granted);
        Ok(keys)
    }

    fn kept_by(&self, kind: &str, owner: &str) -> Result<OwnedIds> {
        let all = self.owned(kind)?;
        let others: HashSet<String> = all.iter().filter(|(_, by)| by != owner).map(|(id, _)| id.clone()).collect();
        let mine: HashSet<String> = all.into_iter().filter(|(_, by)| by == owner).map(|(id, _)| id).collect();
        Ok(OwnedIds { mine, others, local: owner == LOCAL_USER })
    }

    pub fn owned_ids(&self, kind: &str, owner: &str) -> Result<OwnedIds> {
        self.reach(kind, owner)
    }
}

impl Store {
    pub fn put_git_token(&self, token: &str, owner: &str, connection: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO git_tokens (token, owner, connection) VALUES (?1, ?2, ?3)
                 ON CONFLICT (token) DO UPDATE SET owner = excluded.owner, connection = excluded.connection",
                args![token, owner, connection],
            )?;
            Ok(())
        })
    }

    pub fn git_token(&self, token: &str) -> Result<Option<(String, String)>> {
        self.read(|conn| {
            let row = conn.row("SELECT owner, connection FROM git_tokens WHERE token = ?1", args![token])?;
            Ok(row.map(|row| Ok::<_, database::Error>((row.get(0)?, row.get(1)?))).transpose()?)
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct OwnedIds {
    mine: HashSet<String>,
    others: HashSet<String>,
    local: bool,
}

impl OwnedIds {
    pub fn contains(&self, id: &str) -> bool {
        self.mine.contains(id) || (self.local && !self.others.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use domain::principal::UserId;
    use domain::tenancy::GroupRole;
    use serde_json::json;

    use super::CONNECTION;
    use crate::{ConnectionRecord, Store};

    fn record(id: &str) -> ConnectionRecord {
        ConnectionRecord {
            id: id.to_owned(),
            provider: "board".to_owned(),
            label: id.to_owned(),
            account: None,
            capabilities: Vec::new(),
            settings: json!({}),
        }
    }

    #[test]
    fn a_group_connection_is_used_by_its_members_and_not_by_the_others() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.set_member("a", &ana, GroupRole::Member).expect("member");
        store.save_connection(&record("group-board")).expect("saved");
        store.save_connection(&record("ana-board")).expect("saved");
        store.save_connection(&record("bia-board")).expect("saved");
        store.set_owner(CONNECTION, "group-board", "group:a").expect("group owner");
        store.set_owner(CONNECTION, "ana-board", "ana").expect("person owner");
        store.set_owner(CONNECTION, "bia-board", "bia").expect("other owner");
        let visible: Vec<String> =
            store.connections_of("ana").expect("ana").into_iter().map(|record| record.id).collect();
        assert_eq!(visible.len(), 2);
        assert!(visible.contains(&"ana-board".to_owned()) && visible.contains(&"group-board".to_owned()));
        let bia: Vec<String> = store.connections_of("bia").expect("bia").into_iter().map(|record| record.id).collect();
        assert_eq!(bia, vec!["bia-board".to_owned()]);
    }

    #[test]
    fn a_circle_holds_the_groups_one_belongs_to_and_not_the_ones_that_granted_access() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_group("a", "A").expect("a");
        store.create_group("b", "B").expect("b");
        store.set_member("a", &ana, GroupRole::Member).expect("member");
        store.grant("group:b", "group:a").expect("b grants a");
        store.set_service_owner("service:agent:dev", "group:a").expect("account");
        assert_eq!(store.circle_of("ana").expect("ana"), ["ana", "group:a"]);
        assert_eq!(store.circle_of("service:agent:dev").expect("dev"), ["service:agent:dev", "group:a"]);
        assert!(store.reach_of("ana").expect("reach").contains(&"group:b".to_owned()));
    }
}
