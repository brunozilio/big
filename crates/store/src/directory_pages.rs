use std::collections::BTreeSet;

use database::{Conn, Dialect, Row, Value, args};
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

pub(crate) struct Terms {
    table: &'static str,
    of: &'static str,
}

const PERSON_TERMS: Terms = Terms { table: "person_terms", of: "users" };
const GROUP_TERMS: Terms = Terms { table: "group_terms", of: "directory_groups" };
const LONGEST_TERM: usize = 3;
const RARE_ENOUGH: i64 = 500;
const FOLDING: i64 = 0x7374_6f72_655f_666f;

fn terms_in(text: &str) -> BTreeSet<String> {
    let chars: Vec<char> = text.chars().collect();
    (1..=LONGEST_TERM).flat_map(|length| chars.windows(length)).filter(|term| !term.contains(&'\n')).map(String::from_iter).collect()
}

fn index(conn: &mut dyn Conn, terms: &Terms, id: &str, key: &str, text: &str) -> database::Result<()> {
    conn.execute(&format!("DELETE FROM {} WHERE id = ?1", terms.table), args![id])?;
    let found: Vec<String> = terms_in(text).into_iter().collect();
    if found.is_empty() {
        return Ok(());
    }
    let rows: Vec<String> = (0..found.len()).map(|at| format!("(?{}, ?2, ?1)", at + 3)).collect();
    let sql = format!(
        "INSERT INTO {} (term, sort_key, id) VALUES {} ON CONFLICT (term, sort_key, id) DO NOTHING",
        terms.table,
        rows.join(", ")
    );
    let mut bound: Vec<Value> = args![id, key].to_vec();
    bound.extend(found.into_iter().map(Value::Text));
    conn.execute(&sql, &bound)?;
    Ok(())
}

pub(crate) fn refold_user(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    let Some(row) = conn.row("SELECT name, email, sort_key, search FROM users WHERE id = ?1", args![id])? else {
        return Ok(());
    };
    let (name, email): (String, Option<String>) = (row.get(0)?, row.get(1)?);
    let (had_key, had_text): (String, String) = (row.get(2)?, row.get(3)?);
    let (name, email) = (folded(&name), folded(&email.unwrap_or_default()));
    let key = if name.is_empty() { email.clone() } else { name.clone() };
    let text = format!("{name}\n{email}");
    if (had_key.as_str(), had_text.as_str()) == (key.as_str(), text.as_str()) {
        return Ok(());
    }
    conn.execute("UPDATE users SET sort_key = ?2, search = ?3 WHERE id = ?1", args![id, key, text])?;
    index(conn, &PERSON_TERMS, id, &key, &text)
}

pub(crate) fn refold_group(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    let Some(row) = conn.row("SELECT name, sort_key FROM directory_groups WHERE id = ?1", args![id])? else {
        return Ok(());
    };
    let (name, had): (String, String) = (row.get(0)?, row.get(1)?);
    let key = folded(&name);
    if key == had {
        return Ok(());
    }
    conn.execute("UPDATE directory_groups SET sort_key = ?2 WHERE id = ?1", args![id, key])?;
    index(conn, &GROUP_TERMS, id, &key, &key)
}

pub(crate) fn forget_person(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    conn.execute("DELETE FROM person_terms WHERE id = ?1", args![id])?;
    Ok(())
}

pub(crate) fn forget_group(conn: &mut dyn Conn, id: &str) -> database::Result<()> {
    conn.execute("DELETE FROM group_terms WHERE id = ?1", args![id])?;
    Ok(())
}

pub(crate) fn fold_what_was_written_before(conn: &mut dyn Conn) -> database::Result<()> {
    if conn.dialect() == Dialect::Postgres {
        conn.batch(&format!("SELECT pg_advisory_xact_lock({FOLDING})"))?;
    }
    let people: Vec<String> = conn.all("SELECT id FROM users WHERE search = '' ORDER BY id", &[])?;
    for id in people {
        refold_user(conn, &id)?;
    }
    let groups: Vec<String> = conn.all("SELECT id FROM directory_groups WHERE sort_key = '' ORDER BY id", &[])?;
    for id in groups {
        refold_group(conn, &id)?;
    }
    Ok(())
}

fn rarest(conn: &mut dyn Conn, terms: &Terms, text: &str) -> database::Result<Option<String>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= LONGEST_TERM {
        return Ok((!chars.is_empty()).then(|| text.to_owned()));
    }
    let sql = format!(
        "SELECT COUNT(*) FROM (SELECT 1 FROM {} WHERE term = ?1 LIMIT {RARE_ENOUGH}) found",
        terms.table
    );
    let mut best: Option<(i64, String)> = None;
    for term in chars.windows(LONGEST_TERM).map(String::from_iter) {
        let count: i64 = conn.one(&sql, args![term])?.unwrap_or(0);
        if best.as_ref().is_none_or(|(least, _)| count < *least) {
            best = Some((count, term));
        }
    }
    Ok(best.map(|(_, term)| term))
}

pub(crate) struct Asked<'a> {
    terms: &'static Terms,
    columns: &'static str,
    joined: &'a str,
    kept: &'a str,
    scope: &'a str,
    text: &'static str,
}

pub(crate) fn statement(asked: &Asked<'_>, length: usize) -> String {
    let Asked { terms: Terms { table, of }, columns, joined, kept, text, .. } = asked;
    let (from, order, term) = if length > 0 {
        (format!("{table} t JOIN {of} d ON d.id = t.id"), "t", "t.term = ?5 AND ")
    } else {
        (format!("{of} d"), "d", "")
    };
    let whole = if length > LONGEST_TERM { format!("REPLACE(d.{text}, ?6, '') <> d.{text} AND ") } else { String::new() };
    format!(
        "SELECT {columns} FROM {from} {joined}
         WHERE {term}{whole}{kept} AND ({order}.sort_key, {order}.id) > (?2, ?3)
         ORDER BY {order}.sort_key, {order}.id LIMIT ?4"
    )
}

fn paged<T>(
    conn: &mut dyn Conn,
    asked: &Asked<'_>,
    search: &Search,
    read: impl Fn(&Row) -> database::Result<(T, Cursor)>,
) -> database::Result<Page<T>> {
    let limit = search.limit.max(1);
    let most = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let (key, id) = search.after.as_ref().map_or(("", ""), |after| (after.key.as_str(), after.id.as_str()));
    let text = folded(&search.text);
    let length = text.chars().count();
    let mut bound: Vec<Value> = args![asked.scope, key, id, most].to_vec();
    bound.extend(rarest(conn, asked.terms, &text)?.map(Value::Text));
    if length > LONGEST_TERM {
        bound.push(Value::Text(text));
    }
    let rows = conn.query(&statement(asked, length), &bound)?;
    let mut found: Vec<(T, Cursor)> = rows.iter().map(read).collect::<database::Result<_>>()?;
    let more = found.len() > limit;
    found.truncate(limit);
    let next = if more { found.last().map(|(_, cursor)| cursor.clone()) } else { None };
    Ok(Page { items: found.into_iter().map(|(item, _)| item).collect(), next })
}

const PERSON_COLUMNS: &str = "d.id, d.email, d.name, d.external, NULL, d.sort_key";
const MEMBER_COLUMNS: &str = "d.id, d.email, d.name, d.external, m.role, d.sort_key";
const MEMBERS: &str = "JOIN group_members m ON m.\"user\" = d.id AND m.group_id = ?1";
const NOT_MEMBER: &str =
    "NOT EXISTS (SELECT 1 FROM group_members m WHERE m.\"user\" = d.id AND m.group_id = ?1)";

pub(crate) fn people_asked(within: PeopleIn<'_>) -> Asked<'_> {
    let (scope, columns, joined, kept) = match within {
        PeopleIn::Directory => ("", PERSON_COLUMNS, "", "d.id <> ?1"),
        PeopleIn::Group(group) => (group, MEMBER_COLUMNS, MEMBERS, "d.id <> ''"),
        PeopleIn::OutOf(group) => (group, PERSON_COLUMNS, "", NOT_MEMBER),
    };
    Asked { terms: &PERSON_TERMS, columns, joined, kept, scope, text: "search" }
}

fn groups_kept(within: GroupsIn<'_>) -> (String, String) {
    let held = "(SELECT group_id FROM group_members WHERE \"user\" = ?1)";
    let from = GROUP_PREFIX.len() + 1;
    let shared =
        format!("(SELECT SUBSTR(grantee, {from}) FROM owner_grants WHERE grantor = ?1 AND grantee LIKE '{GROUP_PREFIX}%')");
    let owner = |group: &str| Owner::Group(group.to_owned()).key();
    match within {
        GroupsIn::Directory => (String::new(), "d.id <> ?1".to_owned()),
        GroupsIn::Of(person) => (person.to_owned(), format!("d.id IN {held}")),
        GroupsIn::Without(person) => (person.to_owned(), format!("d.id NOT IN {held}")),
        GroupsIn::SharedBy(group) => (owner(group), format!("d.id IN {shared}")),
        GroupsIn::UnsharedBy(group) => {
            (owner(group), format!("'{GROUP_PREFIX}' || d.id <> ?1 AND d.id NOT IN {shared}"))
        }
    }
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
    Ok((Group { id: id.clone(), name: row.get(1)?, logo: row.get(3)? }, Cursor { key: row.get(2)?, id }))
}

impl Store {
    pub fn people_page(&self, within: PeopleIn<'_>, search: &Search) -> Result<Page<Entry>> {
        let asked = people_asked(within);
        self.read(|conn| Ok(paged(conn, &asked, search, entry)?))
    }

    pub fn groups_page(&self, within: GroupsIn<'_>, search: &Search) -> Result<Page<Group>> {
        let (scope, kept) = groups_kept(within);
        let columns = "d.id, d.name, d.sort_key, d.logo_tag";
        let asked = Asked { terms: &GROUP_TERMS, columns, joined: "", kept: &kept, scope: &scope, text: "sort_key" };
        self.read(|conn| Ok(paged(conn, &asked, search, group)?))
    }

    pub fn group(&self, id: &str) -> Result<Option<Group>> {
        self.read(|conn| {
            let row = conn.row("SELECT id, name, sort_key, logo_tag FROM directory_groups WHERE id = ?1", args![id])?;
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
#[path = "directory_plan_tests.rs"]
mod tests;
