use database::{Conn, args};
use domain::principal::UserId;
use domain::tenancy::{GroupRole, Membership, Owner};

use crate::directory_pages::{forget_group, refold_group};
use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub logo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub group: String,
    pub user: UserId,
    pub role: GroupRole,
}

pub(crate) fn role_of(text: &str) -> database::Result<GroupRole> {
    GroupRole::parse(text).ok_or_else(|| database::Error::decode(format!("unknown group role {text}")))
}

fn members(conn: &mut dyn Conn, sql: &str, key: &str) -> database::Result<Vec<Member>> {
    let rows = conn.query(sql, args![key])?;
    rows.iter()
        .map(|row| {
            let role: String = row.get(2)?;
            Ok(Member { group: row.get(0)?, user: UserId(row.get(1)?), role: role_of(&role)? })
        })
        .collect()
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in crate::directory_pages::folded(name).chars() {
        match c {
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ if !out.ends_with('-') && !out.is_empty() => out.push('-'),
            _ => {}
        }
    }
    let trimmed: String = out.trim_end_matches('-').chars().take(56).collect();
    if trimmed.is_empty() { "group".to_owned() } else { trimmed }
}

fn free_id(conn: &mut dyn Conn, name: &str) -> database::Result<String> {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while conn.one::<String>("SELECT id FROM directory_groups WHERE id = ?1", args![id])?.is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    Ok(id)
}

impl Store {
    pub fn create_group(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO directory_groups (id, name) VALUES (?1, ?2) ON CONFLICT (id) DO NOTHING",
                args![id, name],
            )?;
            Ok(refold_group(conn, id)?)
        })
    }

    pub fn create_named_group(&self, name: &str) -> Result<String> {
        self.write(|conn| {
            let id = free_id(conn, name)?;
            conn.execute("INSERT INTO directory_groups (id, name) VALUES (?1, ?2)", args![id.as_str(), name])?;
            refold_group(conn, &id)?;
            Ok(id)
        })
    }

    pub fn rename_group(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("UPDATE directory_groups SET name = ?2 WHERE id = ?1", args![id, name])?;
            Ok(refold_group(conn, id)?)
        })
    }

    pub fn set_group_logo(&self, id: &str, logo: Option<(&str, &str)>) -> Result<()> {
        let (tag, data) = (logo.map(|(tag, _)| tag), logo.map(|(_, data)| data));
        self.write(|conn| {
            conn.execute("UPDATE directory_groups SET logo_tag = ?2, logo = ?3 WHERE id = ?1", args![id, tag, data])?;
            Ok(())
        })
    }

    pub fn group_logo(&self, id: &str) -> Result<Option<String>> {
        self.read(|conn| {
            let row = conn.row("SELECT logo FROM directory_groups WHERE id = ?1", args![id])?;
            Ok(row.as_ref().map(|row| row.get::<Option<String>>(0)).transpose()?.flatten())
        })
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        let owner = Owner::Group(id.to_owned()).key();
        self.write(|conn| {
            conn.execute("DELETE FROM group_members WHERE group_id = ?1", args![id])?;
            conn.execute("DELETE FROM owner_grants WHERE grantor = ?1 OR grantee = ?1", args![owner.as_str()])?;
            conn.execute("DELETE FROM git_lends WHERE owner = ?1", args![owner.as_str()])?;
            let org = Owner::Org.key();
            conn.execute("UPDATE service_accounts SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            conn.execute("UPDATE ownership SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            forget_group(conn, id)?;
            conn.execute("DELETE FROM directory_groups WHERE id = ?1", args![id])?;
            Ok(())
        })
    }

    pub fn set_member(&self, group: &str, user: &UserId, role: GroupRole) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO group_members (group_id, \"user\", role) VALUES (?1, ?2, ?3)
                 ON CONFLICT (group_id, \"user\") DO UPDATE SET role = excluded.role",
                args![group, user.as_str(), role.key()],
            )?;
            Ok(())
        })
    }

    pub fn remove_member(&self, group: &str, user: &UserId) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM group_members WHERE group_id = ?1 AND \"user\" = ?2", args![group, user.as_str()])?;
            conn.execute("DELETE FROM git_lends WHERE owner = ?1", args![user.as_str()])?;
            Ok(())
        })
    }

    pub fn group_members(&self, group: &str) -> Result<Vec<(UserId, GroupRole)>> {
        let sql = "SELECT group_id, \"user\", role FROM group_members WHERE group_id = ?1 ORDER BY \"user\"";
        let found = self.read(|conn| Ok(members(conn, sql, group)?))?;
        Ok(found.into_iter().map(|member| (member.user, member.role)).collect())
    }

    pub fn memberships_of(&self, user: &UserId) -> Result<Vec<Membership>> {
        let sql = "SELECT group_id, \"user\", role FROM group_members WHERE \"user\" = ?1 ORDER BY group_id";
        let found = self.read(|conn| Ok(members(conn, sql, user.as_str())?))?;
        Ok(found.into_iter().map(|member| Membership { group: member.group, role: member.role }).collect())
    }
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
