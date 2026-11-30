use database::args;
use domain::principal::UserId;
use domain::tenancy::{Membership, Owner, TeamRole};

use crate::{Result, Store};

impl Store {
    pub fn create_team(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("INSERT INTO teams (id, name) VALUES (?1, ?2) ON CONFLICT (id) DO NOTHING", args![id, name])?;
            Ok(())
        })
    }

    pub fn rename_team(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("UPDATE teams SET name = ?2 WHERE id = ?1", args![id, name])?;
            Ok(())
        })
    }

    pub fn delete_team(&self, id: &str) -> Result<()> {
        let owner = Owner::Team(id.to_owned()).key();
        self.write(|conn| {
            let parent: Option<String> = conn.one("SELECT parent FROM teams WHERE id = ?1", args![id])?.flatten();
            conn.execute("UPDATE teams SET parent = ?2 WHERE parent = ?1", args![id, parent])?;
            conn.execute("DELETE FROM team_groups WHERE team = ?1 OR member = ?1", args![id])?;
            conn.execute("DELETE FROM team_members WHERE team = ?1", args![id])?;
            conn.execute("DELETE FROM owner_grants WHERE grantor = ?1 OR grantee = ?1", args![owner.as_str()])?;
            let org = Owner::Org.key();
            conn.execute("UPDATE service_accounts SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            conn.execute("UPDATE ownership SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            conn.execute("DELETE FROM teams WHERE id = ?1", args![id])?;
            Ok(())
        })
    }

    pub fn team_names(&self) -> Result<Vec<(String, String)>> {
        self.read(|conn| {
            let rows = conn.query("SELECT id, name FROM teams ORDER BY id", &[])?;
            Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<_>>()?)
        })
    }

    pub fn set_member(&self, team: &str, user: &UserId, role: TeamRole) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO team_members (team, \"user\", role) VALUES (?1, ?2, ?3)
                 ON CONFLICT (team, \"user\") DO UPDATE SET role = excluded.role",
                args![team, user.as_str(), role.key()],
            )?;
            Ok(())
        })
    }

    pub fn remove_member(&self, team: &str, user: &UserId) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM team_members WHERE team = ?1 AND \"user\" = ?2", args![team, user.as_str()])?;
            Ok(())
        })
    }

    pub fn team_members(&self, team: &str) -> Result<Vec<(UserId, TeamRole)>> {
        self.read(|conn| {
            let rows = conn.query("SELECT \"user\", role FROM team_members WHERE team = ?1 ORDER BY \"user\"", args![team])?;
            Ok(rows
                .iter()
                .map(|row| {
                    let role: String = row.get(1)?;
                    let role = TeamRole::parse(&role).ok_or_else(|| database::Error::decode(format!("unknown team role {role}")))?;
                    Ok((UserId(row.get(0)?), role))
                })
                .collect::<database::Result<_>>()?)
        })
    }

    pub fn memberships_of(&self, user: &UserId) -> Result<Vec<Membership>> {
        self.read(|conn| {
            let direct: Option<String> =
                conn.one("SELECT team FROM team_members WHERE \"user\" = ?1 LIMIT 1", args![user.as_str()])?;
            if direct.is_none() {
                return Ok(Vec::new());
            }
            Ok(crate::directory::load(conn)?.memberships(user))
        })
    }
}

#[cfg(test)]
mod tests {
    use domain::principal::UserId;
    use domain::tenancy::TeamRole;

    use crate::Store;

    #[test]
    fn a_member_keeps_one_role_per_team_and_leaves_it_cleanly() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_team("a", "Time A").expect("team");
        store.set_member("a", &ana, TeamRole::Member).expect("member");
        store.set_member("a", &ana, TeamRole::Lead).expect("promoted");
        let held = store.memberships_of(&ana).expect("memberships");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].role, TeamRole::Lead);
        store.remove_member("a", &ana).expect("removed");
        assert!(store.memberships_of(&ana).expect("memberships").is_empty());
    }

    #[test]
    fn teams_are_listed_once_each_and_creating_one_twice_changes_nothing() {
        let store = Store::in_memory(100).expect("store");
        store.create_team("b", "Time B").expect("team");
        store.create_team("b", "outro nome").expect("again");
        store.create_team("a", "Time A").expect("team");
        let names = store.team_names().expect("teams");
        assert_eq!(names, vec![("a".to_owned(), "Time A".to_owned()), ("b".to_owned(), "Time B".to_owned())]);
    }

    #[test]
    fn a_renamed_team_keeps_its_id_and_a_deleted_one_leaves_nothing_behind() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_team("a", "Time A").expect("team");
        store.create_team("b", "Time B").expect("team");
        store.set_member("a", &ana, TeamRole::Member).expect("member");
        store.grant("team:a", "team:b").expect("granted");
        store.grant("team:b", "team:a").expect("granted back");
        store.set_service_owner("service:workflow:default", "team:a").expect("owned");
        store.set_owner("connection", "jira-a", "team:a").expect("connection owned");
        store.rename_team("a", "Outro nome").expect("renamed");
        assert_eq!(store.team_names().expect("teams")[0], ("a".to_owned(), "Outro nome".to_owned()));
        store.delete_team("a").expect("deleted");
        assert_eq!(store.team_names().expect("teams"), vec![("b".to_owned(), "Time B".to_owned())]);
        assert!(store.memberships_of(&ana).expect("memberships").is_empty());
        assert!(store.grants_from("team:b").expect("grants").is_empty());
        assert!(store.grantors_of("team:b").expect("grantors").is_empty());
        assert_eq!(store.service_owner("service:workflow:default").expect("owner"), Some("org".to_owned()));
        assert_eq!(store.owner_of("connection", "jira-a").expect("owner"), "org");
    }

    #[test]
    fn memberships_only_show_the_asked_user() {
        let store = Store::in_memory(100).expect("store");
        store.set_member("a", &UserId("ana".into()), TeamRole::Member).expect("ana");
        store.set_member("a", &UserId("bia".into()), TeamRole::Lead).expect("bia");
        assert_eq!(store.memberships_of(&UserId("bia".into())).expect("bia")[0].role, TeamRole::Lead);
        assert_eq!(store.memberships_of(&UserId("nobody".into())).expect("none").len(), 0);
    }
}
