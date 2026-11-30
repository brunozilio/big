use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::{Principal, UserId};
use domain::tenancy::TeamRole;
use serde::Deserialize;
use store::directory::Placed;

use super::{document, named};
use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct NewArea {
    name: String,
    #[serde(default)]
    parent: Option<String>,
}

#[derive(Deserialize)]
pub struct EditedArea {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    parent: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Joined {
    #[serde(default)]
    role: Option<String>,
}

fn unknown_area() -> ApiError {
    ApiError::missing(said("There is no such area.", "No existe esa área.", "Não existe essa área."))
}

fn cycle() -> ApiError {
    ApiError::bad(said(
        "An area cannot end up inside itself.",
        "Un área no puede quedar dentro de sí misma.",
        "Uma área não pode ficar dentro dela mesma.",
    ))
}

fn placed(outcome: Placed) -> ApiResult<()> {
    match outcome {
        Placed::Done => Ok(()),
        Placed::Unknown => Err(unknown_area()),
        Placed::Cycle => Err(cycle()),
    }
}

fn parent_of(parent: Option<&str>) -> Option<&str> {
    parent.map(str::trim).filter(|parent| !parent.is_empty())
}

fn known_area(ctx: &Ctx, area: &str) -> ApiResult<()> {
    match ctx.backend.store.directory()?.area(area) {
        Some(_) => Ok(()),
        None => Err(unknown_area()),
    }
}

pub async fn create_area(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Json(new): Json<NewArea>,
) -> ApiResult<Response> {
    let name = named(&new.name)?;
    let id = ctx.backend.store.create_area(name, parent_of(new.parent.as_deref()))?.ok_or_else(unknown_area)?;
    tracing::info!(target: "audit", team = %id, "directory.area_created");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn edit_area(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(area): Path<String>,
    Json(edited): Json<EditedArea>,
) -> ApiResult<Response> {
    known_area(&ctx, &area)?;
    let store = &ctx.backend.store;
    if let Some(name) = &edited.name {
        store.rename_team(&area, named(name)?)?;
    }
    if let Some(parent) = &edited.parent {
        placed(store.move_area(&area, parent_of(Some(parent)))?)?;
    }
    tracing::info!(target: "audit", team = %area, "directory.area_edited");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn remove_area(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(area): Path<String>,
) -> ApiResult<Response> {
    known_area(&ctx, &area)?;
    ctx.backend.store.delete_team(&area)?;
    tracing::info!(target: "audit", team = %area, "directory.area_removed");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn add_member(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((area, person)): Path<(String, String)>,
    joined: Option<Json<Joined>>,
) -> ApiResult<Response> {
    known_area(&ctx, &area)?;
    let user = UserId(person);
    let store = &ctx.backend.store;
    store.user(&user)?.ok_or_else(crate::auth::no_person)?;
    let role =
        joined.and_then(|Json(joined)| joined.role).as_deref().and_then(TeamRole::parse).unwrap_or(TeamRole::Member);
    store.set_member(&area, &user, role)?;
    tracing::info!(target: "audit", team = %area, user = %user, role = role.key(), "directory.member_added");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn remove_member(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((area, person)): Path<(String, String)>,
) -> ApiResult<Response> {
    let user = UserId(person);
    ctx.backend.store.remove_member(&area, &user)?;
    tracing::info!(target: "audit", team = %area, user = %user, "directory.member_removed");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn add_area(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((area, member)): Path<(String, String)>,
) -> ApiResult<Response> {
    placed(ctx.backend.store.nest_area(&area, &member)?)?;
    tracing::info!(target: "audit", team = %area, member = %member, "directory.area_nested");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn remove_area_member(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((area, member)): Path<(String, String)>,
) -> ApiResult<Response> {
    ctx.backend.store.unnest_area(&area, &member)?;
    tracing::info!(target: "audit", team = %area, member = %member, "directory.area_unnested");
    Ok(reply(document(&ctx, &me)?))
}
