mod areas;

pub use areas::{add_area, add_member, create_area, edit_area, remove_area, remove_area_member, remove_member};

use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::{Principal, UserId, normalized_login};
use domain::tenancy::Owner;
use serde::Deserialize;
use serde_json::{Value, json};
use store::Store;

use crate::error::{ApiError, ApiResult, json as reply, said};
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

fn person_json(store: &Store, directory: &store::directory::Directory, person: &store::Person) -> ApiResult<Value> {
    let principal = &person.principal;
    let areas: Vec<Value> = directory
        .held_by(&principal.user)
        .into_iter()
        .map(|held| json!({ "area": held.area, "via": held.via }))
        .collect();
    let password = store.password_of(&principal.user)?.is_some();
    Ok(json!({
        "id": principal.user,
        "name": principal.name,
        "email": principal.email,
        "password": password,
        "sessions": person.sessions,
        "areas": areas,
    }))
}

fn area_json(store: &Store, directory: &store::directory::Directory, area: &store::directory::Area) -> ApiResult<Value> {
    let people: Vec<Value> = directory
        .members
        .iter()
        .filter(|member| member.area == area.id)
        .map(|member| json!({ "person": member.user, "role": member.role.key() }))
        .collect();
    let areas: Vec<&String> =
        directory.nested.iter().filter(|(group, _)| *group == area.id).map(|(_, member)| member).collect();
    let grants_to: Vec<String> = store
        .grants_from(&Owner::Team(area.id.clone()).key())?
        .into_iter()
        .filter_map(|key| match Owner::parse(&key) {
            Some(Owner::Team(team)) => Some(team),
            _ => None,
        })
        .collect();
    Ok(json!({
        "id": area.id,
        "name": area.name,
        "parent": area.parent,
        "people": people,
        "areas": areas,
        "grantsTo": grants_to,
    }))
}

pub fn document(ctx: &Ctx, me: &Principal) -> ApiResult<Value> {
    let store = &ctx.backend.store;
    ensure_local(store);
    let directory = store.directory()?;
    let people: Vec<Value> = store
        .people(crate::auth::settings::now())?
        .iter()
        .map(|person| person_json(store, &directory, person))
        .collect::<ApiResult<_>>()?;
    let areas: Vec<Value> =
        directory.areas.iter().map(|area| area_json(store, &directory, area)).collect::<ApiResult<_>>()?;
    Ok(json!({ "me": me.user, "people": people, "areas": areas }))
}

pub async fn list(State(ctx): State<Ctx>, Extension(me): Extension<Principal>) -> ApiResult<Response> {
    Ok(reply(document(&ctx, &me)?))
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
    Ok(reply(document(&ctx, &me)?))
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
    Ok(reply(document(&ctx, &me)?))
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
    Ok(reply(document(&ctx, &me)?))
}
