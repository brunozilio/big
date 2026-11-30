mod groups;

pub use groups::{create_group, group, groups, remove_group, remove_member, rename_group, set_member};

use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::{Principal, UserId, normalized_login};
use domain::tenancy::GroupRole;
use serde::Deserialize;
use serde_json::{Value, json};
use store::Store;
use store::directory_pages::{Cursor, Entry, GroupsIn, Page, PeopleIn, Search};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct NewPerson {
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
}

#[derive(Deserialize)]
pub struct EditedPerson {
    name: String,
    #[serde(default)]
    email: String,
}

pub fn ensure_local(store: &Store) {
    if crate::scope::shared_mode() {
        return;
    }
    let local = Principal::local(brand::auth::LOCAL_EMAIL.trim());
    if let Err(error) = store.add_user(&local, crate::auth::settings::now()) {
        tracing::warn!(%error, "the local person could not be kept in the directory");
    }
}

fn entry_json(entry: &Entry, me: &Principal) -> Value {
    json!({
        "id": entry.principal.user,
        "name": entry.principal.name,
        "email": entry.principal.email,
        "external": entry.external,
        "self": entry.principal.user == me.user,
        "role": entry.role.map(GroupRole::key),
    })
}

fn person_reply(ctx: &Ctx, user: &UserId, me: &Principal) -> ApiResult<Response> {
    let found = ctx.backend.store.person_entry(user, crate::auth::settings::now())?;
    let (entry, sessions) = found.ok_or_else(crate::auth::no_person)?;
    let mut shown = entry_json(&entry, me);
    shown["sessions"] = json!(sessions);
    Ok(reply(shown))
}

fn bad_page() -> ApiError {
    ApiError::bad(said("That page does not exist.", "Esa página no existe.", "Essa página não existe."))
}

fn size(text: &str, fallback: usize) -> usize {
    text.trim().parse().ok().filter(|size| *size > 0).unwrap_or(fallback)
}

pub fn limit_of(asked: Option<usize>, page: &str, most: &str) -> usize {
    let page = size(page, 50);
    asked.unwrap_or(page).clamp(1, size(most, page).max(page))
}

fn cursor_of(text: &str) -> ApiResult<Option<Cursor>> {
    if text.is_empty() {
        return Ok(None);
    }
    let (key, id): (String, String) = serde_json::from_str(text).map_err(|_| bad_page())?;
    Ok(Some(Cursor { key, id }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Asked {
    q: String,
    cursor: String,
    limit: Option<usize>,
    group: Option<String>,
    out_of: Option<String>,
    person: Option<String>,
    without: Option<String>,
    shared_by: Option<String>,
    unshared_by: Option<String>,
}

impl Asked {
    fn search(&self) -> ApiResult<Search> {
        let limit = limit_of(self.limit, brand::directory::PAGE, brand::directory::MOST_PAGE);
        Ok(Search { text: self.q.clone(), after: cursor_of(&self.cursor)?, limit })
    }

    fn people(&self) -> PeopleIn<'_> {
        match (&self.group, &self.out_of) {
            (Some(group), _) => PeopleIn::Group(group),
            (None, Some(group)) => PeopleIn::OutOf(group),
            (None, None) => PeopleIn::Directory,
        }
    }

    fn groups(&self) -> GroupsIn<'_> {
        if let Some(person) = &self.person {
            return GroupsIn::Of(person);
        }
        if let Some(person) = &self.without {
            return GroupsIn::Without(person);
        }
        if let Some(group) = &self.shared_by {
            return GroupsIn::SharedBy(group);
        }
        self.unshared_by.as_deref().map_or(GroupsIn::Directory, GroupsIn::UnsharedBy)
    }
}

fn page_json<T>(page: Page<T>, shown: impl Fn(&T) -> Value) -> Response {
    let items: Vec<Value> = page.items.iter().map(shown).collect();
    let next = page.next.map(|cursor| json!([cursor.key, cursor.id]).to_string());
    reply(json!({ "items": items, "next": next }))
}

pub async fn people(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Query(asked): Query<Asked>,
) -> ApiResult<Response> {
    let store = &ctx.backend.store;
    ensure_local(store);
    let page = store.people_page(asked.people(), &asked.search()?)?;
    Ok(page_json(page, |entry| entry_json(entry, &me)))
}

pub async fn person(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    person_reply(&ctx, &UserId(id), &me)
}

fn named(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(ApiError::bad(said("A name is needed.", "Falta el nombre.", "Falta o nome.")));
    }
    Ok(name)
}

fn login_of(text: &str) -> ApiResult<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    normalized_login(text).ok_or_else(crate::auth::bad_login)
}

pub async fn add_person(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Json(added): Json<NewPerson>,
) -> ApiResult<Response> {
    let name = named(&added.name)?.to_owned();
    let email = login_of(&added.email)?;
    let hash = match added.password.as_str() {
        "" => None,
        _ if email.is_empty() => return Err(crate::auth::bad_login()),
        password => Some(crate::auth::hashed(password)?),
    };
    let user = UserId(format!("u-{}", uuid::Uuid::new_v4().simple()));
    let store = &ctx.backend.store;
    let now = crate::auth::settings::now();
    if !store.add_person(&Principal { user: user.clone(), email, name }, now)? {
        return Err(crate::auth::taken());
    }
    if let Some(hash) = hash {
        store.set_password(&user, &hash, now)?;
    }
    tracing::info!(target: "audit", user = %user, "directory.person_added");
    person_reply(&ctx, &user, &me)
}

pub async fn edit_person(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(id): Path<String>,
    Json(edited): Json<EditedPerson>,
) -> ApiResult<Response> {
    let user = UserId(id);
    let store = &ctx.backend.store;
    store.user(&user)?.ok_or_else(crate::auth::no_person)?;
    let name = named(&edited.name)?;
    if !store.edit_person(&user, name, &login_of(&edited.email)?)? {
        return Err(crate::auth::taken());
    }
    tracing::info!(target: "audit", user = %user, "directory.person_edited");
    person_reply(&ctx, &user, &me)
}

pub async fn remove_person(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let user = UserId(id);
    if user == me.user {
        return Err(ApiError::bad(said(
            "You cannot remove yourself.",
            "No puedes quitarte a ti mismo.",
            "Você não pode se remover.",
        )));
    }
    let store = &ctx.backend.store;
    store.user(&user)?.ok_or_else(crate::auth::no_person)?;
    store.remove_person(&user)?;
    tracing::info!(target: "audit", user = %user, "directory.person_removed");
    Ok(done())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_size_comes_from_the_configuration_and_is_never_past_its_most() {
        assert_eq!(limit_of(None, "30", "80"), 30);
        assert_eq!(limit_of(Some(500), "30", "80"), 80);
        assert_eq!(limit_of(Some(0), "30", "80"), 1);
        assert_eq!(limit_of(None, "x", ""), 50);
    }

    #[test]
    fn a_cursor_reads_back_and_a_made_up_one_is_refused() {
        let told = json!(["ana \"x\"", "u-1"]).to_string();
        let read = cursor_of(&told).ok().flatten();
        assert_eq!(read, Some(Cursor { key: "ana \"x\"".into(), id: "u-1".into() }));
        assert!(cursor_of("7").is_err());
        assert!(matches!(cursor_of(""), Ok(None)));
    }
}
