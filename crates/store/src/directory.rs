use std::collections::VecDeque;

use database::{Conn, args};
use domain::principal::{Principal, UserId};
use domain::tenancy::{Membership, TeamRole};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub area: String,
    pub user: UserId,
    pub role: TeamRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directory {
    pub areas: Vec<Area>,
    pub nested: Vec<(String, String)>,
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub area: String,
    pub role: TeamRole,
    pub via: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Done,
    Unknown,
    Cycle,
}

pub(crate) fn email_or_none(email: &str) -> Option<&str> {
    Some(email.trim()).filter(|email| !email.is_empty())
}

impl Directory {
    pub fn area(&self, id: &str) -> Option<&Area> {
        self.areas.iter().find(|area| area.id == id)
    }

    fn containers(&self, area: &str) -> Vec<String> {
        let parent = self.area(area).and_then(|found| found.parent.clone());
        let groups = self.nested.iter().filter(|(_, member)| member == area).map(|(group, _)| group.clone());
        parent.into_iter().chain(groups).collect()
    }

    pub fn above(&self, area: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let mut queue: VecDeque<String> = self.containers(area).into();
        while let Some(next) = queue.pop_front() {
            if next == area || found.contains(&next) {
                continue;
            }
            queue.extend(self.containers(&next));
            found.push(next);
        }
        found
    }

    pub fn would_loop(&self, inner: &str, outer: &str) -> bool {
        inner == outer || self.above(outer).iter().any(|area| area == inner)
    }

    pub fn held_by(&self, user: &UserId) -> Vec<Held> {
        let mut held: Vec<Held> = self
            .members
            .iter()
            .filter(|member| member.user == *user)
            .map(|member| Held { area: member.area.clone(), role: member.role, via: None })
            .collect();
        let direct: Vec<String> = held.iter().map(|found| found.area.clone()).collect();
        for area in &direct {
            for outer in self.above(area) {
                if !held.iter().any(|found| found.area == outer) {
                    held.push(Held { area: outer, role: TeamRole::Member, via: Some(area.clone()) });
                }
            }
        }
        held
    }

    pub fn memberships(&self, user: &UserId) -> Vec<Membership> {
        let mut held: Vec<Membership> =
            self.held_by(user).into_iter().map(|found| Membership { team: found.area, role: found.role }).collect();
        held.sort_by(|a, b| a.team.cmp(&b.team));
        held
    }

    pub fn path(&self, area: &str) -> String {
        let mut names: Vec<String> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut at = self.area(area);
        while let Some(found) = at {
            if seen.contains(&found.id) {
                break;
            }
            seen.push(found.id.clone());
            names.push(found.name.clone());
            at = found.parent.as_deref().and_then(|parent| self.area(parent));
        }
        names.reverse();
        names.join(" / ")
    }
}

fn role_of(text: &str) -> database::Result<TeamRole> {
    TeamRole::parse(text).ok_or_else(|| database::Error::decode(format!("unknown team role {text}")))
}

pub(crate) fn load(conn: &mut dyn Conn) -> database::Result<Directory> {
    let areas = conn
        .query("SELECT id, name, parent FROM teams ORDER BY name, id", &[])?
        .iter()
        .map(|row| Ok(Area { id: row.get(0)?, name: row.get(1)?, parent: row.get(2)? }))
        .collect::<database::Result<_>>()?;
    let nested = conn
        .query("SELECT team, member FROM team_groups ORDER BY team, member", &[])?
        .iter()
        .map(|row| Ok((row.get(0)?, row.get(1)?)))
        .collect::<database::Result<_>>()?;
    let members = conn
        .query("SELECT team, \"user\", role FROM team_members ORDER BY team, \"user\"", &[])?
        .iter()
        .map(|row| {
            let role: String = row.get(2)?;
            Ok(Member { area: row.get(0)?, user: UserId(row.get(1)?), role: role_of(&role)? })
        })
        .collect::<database::Result<_>>()?;
    Ok(Directory { areas, nested, members })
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
    if trimmed.is_empty() { "area".to_owned() } else { trimmed }
}

fn free_id(directory: &Directory, name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while directory.area(&id).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

impl Store {
    pub fn directory(&self) -> Result<Directory> {
        self.read(|conn| Ok(load(conn)?))
    }

    pub fn create_area(&self, name: &str, parent: Option<&str>) -> Result<Option<String>> {
        self.write(|conn| {
            let directory = load(conn)?;
            if parent.is_some_and(|parent| directory.area(parent).is_none()) {
                return Ok(None);
            }
            let id = free_id(&directory, name);
            conn.execute("INSERT INTO teams (id, name, parent) VALUES (?1, ?2, ?3)", args![id.as_str(), name, parent])?;
            Ok(Some(id))
        })
    }

    pub fn move_area(&self, id: &str, parent: Option<&str>) -> Result<Placed> {
        self.write(|conn| {
            let directory = load(conn)?;
            if directory.area(id).is_none() || parent.is_some_and(|parent| directory.area(parent).is_none()) {
                return Ok(Placed::Unknown);
            }
            if parent.is_some_and(|parent| directory.would_loop(id, parent)) {
                return Ok(Placed::Cycle);
            }
            conn.execute("UPDATE teams SET parent = ?2 WHERE id = ?1", args![id, parent])?;
            Ok(Placed::Done)
        })
    }

    pub fn nest_area(&self, group: &str, member: &str) -> Result<Placed> {
        self.write(|conn| {
            let directory = load(conn)?;
            if directory.area(group).is_none() || directory.area(member).is_none() {
                return Ok(Placed::Unknown);
            }
            if directory.would_loop(member, group) {
                return Ok(Placed::Cycle);
            }
            conn.execute(
                "INSERT INTO team_groups (team, member) VALUES (?1, ?2) ON CONFLICT (team, member) DO NOTHING",
                args![group, member],
            )?;
            Ok(Placed::Done)
        })
    }

    pub fn unnest_area(&self, group: &str, member: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM team_groups WHERE team = ?1 AND member = ?2", args![group, member])?;
            Ok(())
        })
    }

    pub fn add_person(&self, wanted: &Principal, now: i64) -> Result<bool> {
        if let Some(email) = email_or_none(&wanted.email)
            && self.user_by_email(email)?.is_some()
        {
            return Ok(false);
        }
        self.add_user(wanted, now)
    }

    pub fn edit_person(&self, user: &UserId, name: &str, email: &str) -> Result<bool> {
        let email = email_or_none(email);
        self.write(|conn| {
            if let Some(email) = email {
                let taken: Option<String> =
                    conn.one("SELECT id FROM users WHERE email = ?1 AND id <> ?2", args![email, user.as_str()])?;
                if taken.is_some() {
                    return Ok(false);
                }
            }
            conn.execute("UPDATE users SET name = ?2, email = ?3 WHERE id = ?1", args![user.as_str(), name, email])?;
            Ok(true)
        })
    }

    pub fn remove_person(&self, user: &UserId) -> Result<()> {
        self.write(|conn| {
            for table in ["team_members", "auth_sessions", "passwords", "passkeys", "user_roles"] {
                conn.execute(&format!("DELETE FROM {table} WHERE \"user\" = ?1"), args![user.as_str()])?;
            }
            conn.execute("DELETE FROM users WHERE id = ?1", args![user.as_str()])?;
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;
