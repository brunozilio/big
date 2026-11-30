use database::{Conn, Row, args};
use domain::principal::{Principal, UserId};
use domain::tenancy::{GROUP_PREFIX, GroupRole, Owner};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::groups::{Group, role_of};
use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub key: String,
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    pub text: String,
    pub after: Option<Cursor>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<Cursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub principal: Principal,
    pub external: bool,
    pub role: Option<GroupRole>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleIn<'a> {
    Directory,
    Group(&'a str),
    OutOf(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupsIn<'a> {
    Directory,
    Of(&'a str),
    Without(&'a str),
    SharedBy(&'a str),
    UnsharedBy(&'a str),
}

fn size(text: &str, fallback: usize) -> usize {
    text.trim().parse().ok().filter(|size| *size > 0).unwrap_or(fallback)
}

pub fn limit_of(asked: Option<usize>, page: &str, most: &str) -> usize {
    let page = size(page, 50);
    asked.unwrap_or(page).clamp(1, size(most, page).max(page))
}

pub fn folded(text: &str) -> String {
    text.trim().nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

fn pattern(text: &str) -> String {
    let mut out = String::from("%");
    for c in folded(text).chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

pub(crate) fn refold_user(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    let Some(row) = conn.row("SELECT name, email FROM users WHERE id = ?1", args![id])? else { return Ok(()) };
    let (name, email): (String, Option<String>) = (row.get(0)?, row.get(1)?);
    let (name, email) = (folded(&name), folded(&email.unwrap_or_default()));
    let key = if name.is_empty() { email.clone() } else { name.clone() };
    conn.execute(
        "UPDATE users SET sort_key = ?2, search = ?3 WHERE id = ?1",
        args![id, key, format!("{name}\n{email}")],
    )?;
    Ok(())
}

pub(crate) fn refold_group(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    let name: Option<String> = conn.one("SELECT name FROM directory_groups WHERE id = ?1", args![id])?;
    let key = folded(&name.unwrap_or_default());
    conn.execute("UPDATE directory_groups SET sort_key = ?2 WHERE id = ?1", args![id, key])?;
    Ok(())
}

pub(crate) fn fold_what_was_written_before(conn: &mut dyn Conn) -> database::Result<()> {
    let people: Vec<String> = conn.all("SELECT id FROM users WHERE search = ''", &[])?;
    for id in people {
        refold_user(conn, &id)?;
    }
    let groups: Vec<String> = conn.all("SELECT id FROM directory_groups WHERE sort_key = ''", &[])?;
    for id in groups {
        refold_group(conn, &id)?;
    }
    Ok(())
}

fn paged<T>(
    conn: &mut dyn Conn,
    sql: &str,
    scope: &str,
    search: &Search,
    read: impl Fn(&Row) -> database::Result<(T, Cursor)>,
) -> database::Result<Page<T>> {
    let limit = search.limit.max(1);
    let most = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let (key, id) = search.after.as_ref().map_or(("", ""), |after| (after.key.as_str(), after.id.as_str()));
    let rows = conn.query(sql, args![scope, pattern(&search.text), key, id, most])?;
    let mut found: Vec<(T, Cursor)> = rows.iter().map(read).collect::<database::Result<_>>()?;
    let more = found.len() > limit;
    found.truncate(limit);
    let next = if more { found.last().map(|(_, cursor)| cursor.clone()) } else { None };
    Ok(Page { items: found.into_iter().map(|(item, _)| item).collect(), next })
}

fn entry(row: &Row) -> database::Result<(Entry, Cursor)> {
    let id: String = row.get(0)?;
    let email: Option<String> = row.get(1)?;
    let role: Option<String> = row.get(4)?;
    let principal = Principal { user: UserId(id.clone()), email: email.unwrap_or_default(), name: row.get(2)? };
    let external = row.get::<i64>(3)? != 0;
    let role = role.as_deref().map(role_of).transpose()?;
    Ok((Entry { principal, external, role }, Cursor { key: row.get(5)?, id }))
}

fn group(row: &Row) -> database::Result<(Group, Cursor)> {
    let id: String = row.get(0)?;
    Ok((Group { id: id.clone(), name: row.get(1)? }, Cursor { key: row.get(2)?, id }))
}

impl Store {
    pub fn people_page(&self, within: PeopleIn<'_>, search: &Search) -> Result<Page<Entry>> {
        let (scope, kept) = match within {
            PeopleIn::Directory => ("", ""),
            PeopleIn::Group(group) => (group, "AND m.role IS NOT NULL"),
            PeopleIn::OutOf(group) => (group, "AND m.role IS NULL"),
        };
        let sql = format!(
            "SELECT u.id, u.email, u.name, u.external, m.role, u.sort_key
             FROM users u LEFT JOIN group_members m ON m.\"user\" = u.id AND m.group_id = ?1
             WHERE u.search LIKE ?2 ESCAPE '\\' {kept}
               AND (u.sort_key > ?3 OR (u.sort_key = ?3 AND u.id > ?4))
             ORDER BY u.sort_key, u.id LIMIT ?5"
        );
        self.read(|conn| Ok(paged(conn, &sql, scope, search, entry)?))
    }

    pub fn groups_page(&self, within: GroupsIn<'_>, search: &Search) -> Result<Page<Group>> {
        let member = "EXISTS (SELECT 1 FROM group_members m WHERE m.group_id = d.id AND m.\"user\" = ?1)";
        let shared = format!(
            "EXISTS (SELECT 1 FROM owner_grants g
              WHERE g.grantor = ?1 AND g.grantee = '{GROUP_PREFIX}' || d.id)"
        );
        let owner = |group: &str| Owner::Group(group.to_owned()).key();
        let (scope, kept) = match within {
            GroupsIn::Directory => (String::new(), "d.id <> ?1".to_owned()),
            GroupsIn::Of(person) => (person.to_owned(), member.to_owned()),
            GroupsIn::Without(person) => (person.to_owned(), format!("NOT {member}")),
            GroupsIn::SharedBy(group) => (owner(group), shared),
            GroupsIn::UnsharedBy(group) => {
                (owner(group), format!("'{GROUP_PREFIX}' || d.id <> ?1 AND NOT {shared}"))
            }
        };
        let sql = format!(
            "SELECT d.id, d.name, d.sort_key FROM directory_groups d
             WHERE {kept} AND d.sort_key LIKE ?2 ESCAPE '\\'
               AND (d.sort_key > ?3 OR (d.sort_key = ?3 AND d.id > ?4))
             ORDER BY d.sort_key, d.id LIMIT ?5"
        );
        self.read(|conn| Ok(paged(conn, &sql, &scope, search, group)?))
    }

    pub fn group(&self, id: &str) -> Result<Option<Group>> {
        self.read(|conn| {
            let row = conn.row("SELECT id, name, sort_key FROM directory_groups WHERE id = ?1", args![id])?;
            Ok(row.as_ref().map(group).transpose()?.map(|(found, _)| found))
        })
    }

    pub fn person_entry(&self, id: &UserId, now: i64) -> Result<Option<(Entry, i64)>> {
        self.read(|conn| {
            let row = conn.row(
                "SELECT u.id, u.email, u.name, u.external, NULL, u.sort_key,
                        (SELECT COUNT(*) FROM auth_sessions s WHERE s.\"user\" = u.id AND s.expires > ?2)
                 FROM users u WHERE u.id = ?1",
                args![id.as_str(), now],
            )?;
            let Some(row) = row else { return Ok(None) };
            let (found, _) = entry(&row)?;
            Ok(Some((found, row.get(6)?)))
        })
    }
}

#[cfg(test)]
#[path = "directory_pages_tests.rs"]
mod tests;
