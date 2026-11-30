use database::{Conn, args};
use domain::principal::UserId;
use domain::tenancy::{GroupRole, Membership, Owner};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub group: String,
    pub user: UserId,
    pub role: GroupRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directory {
    pub groups: Vec<Group>,
    pub members: Vec<Member>,
}

impl Directory {
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn memberships(&self, user: &UserId) -> Vec<Membership> {
        self.members
            .iter()
            .filter(|member| member.user == *user)
            .map(|member| Membership { group: member.group.clone(), role: member.role })
            .collect()
    }
}

fn role_of(text: &str) -> database::Result<GroupRole> {
    GroupRole::parse(text).ok_or_else(|| database::Error::decode(format!("unknown group role {text}")))
}

fn members(conn: &mut dyn Conn, sql: &str, key: &str) -> database::Result<Vec<Member>> {
    let rows = if key.is_empty() { conn.query(sql, &[])? } else { conn.query(sql, args![key])? };
    rows.iter()
        .map(|row| {
            let role: String = row.get(2)?;
            Ok(Member { group: row.get(0)?, user: UserId(row.get(1)?), role: role_of(&role)? })
        })
        .collect()
}

fn load(conn: &mut dyn Conn) -> database::Result<Directory> {
    let groups = conn
        .query("SELECT id, name FROM directory_groups ORDER BY name, id", &[])?
        .iter()
        .map(|row| Ok(Group { id: row.get(0)?, name: row.get(1)? }))
        .collect::<database::Result<_>>()?;
    let members = members(conn, "SELECT group_id, \"user\", role FROM group_members ORDER BY group_id, \"user\"", "")?;
    Ok(Directory { groups, members })
}

fn folded(c: char) -> Option<char> {
    let plain = match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    };
    plain.is_ascii_alphanumeric().then_some(plain)
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        match folded(c) {
            Some(kept) => out.push(kept),
            None if !out.ends_with('-') && !out.is_empty() => out.push('-'),
            None => {}
        }
    }
    let trimmed: String = out.trim_end_matches('-').chars().take(56).collect();
    if trimmed.is_empty() { "group".to_owned() } else { trimmed }
}

fn free_id(directory: &Directory, name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while directory.group(&id).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

impl Store {
    pub fn directory(&self) -> Result<Directory> {
        self.read(|conn| Ok(load(conn)?))
    }

    pub fn create_group(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO directory_groups (id, name) VALUES (?1, ?2) ON CONFLICT (id) DO NOTHING",
                args![id, name],
            )?;
            Ok(())
        })
    }

    pub fn create_named_group(&self, name: &str) -> Result<String> {
        self.write(|conn| {
            let id = free_id(&load(conn)?, name);
            conn.execute("INSERT INTO directory_groups (id, name) VALUES (?1, ?2)", args![id.as_str(), name])?;
            Ok(id)
        })
    }

    pub fn rename_group(&self, id: &str, name: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("UPDATE directory_groups SET name = ?2 WHERE id = ?1", args![id, name])?;
            Ok(())
        })
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        let owner = Owner::Group(id.to_owned()).key();
        self.write(|conn| {
            conn.execute("DELETE FROM group_members WHERE group_id = ?1", args![id])?;
            conn.execute("DELETE FROM owner_grants WHERE grantor = ?1 OR grantee = ?1", args![owner.as_str()])?;
            let org = Owner::Org.key();
            conn.execute("UPDATE service_accounts SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            conn.execute("UPDATE ownership SET owner = ?2 WHERE owner = ?1", args![owner.as_str(), org.as_str()])?;
            conn.execute("DELETE FROM directory_groups WHERE id = ?1", args![id])?;
            Ok(())
        })
    }

    pub fn group_names(&self) -> Result<Vec<(String, String)>> {
        Ok(self.directory()?.groups.into_iter().map(|group| (group.id, group.name)).collect())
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
