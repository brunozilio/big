use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;
use serde::Deserialize;

use super::{document, named};
use crate::error::{ApiResult, json as reply};
use crate::groups::{bad_role, known_group};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

#[derive(Deserialize)]
pub struct Joined {
    role: String,
}

pub async fn create_group(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Json(new): Json<Named>,
) -> ApiResult<Response> {
    let id = ctx.backend.store.create_named_group(named(&new.name)?)?;
    tracing::info!(target: "audit", group = %id, "directory.group_created");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn rename_group(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(group): Path<String>,
    Json(renamed): Json<Named>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    ctx.backend.store.rename_group(&group, named(&renamed.name)?)?;
    tracing::info!(target: "audit", group = %group, "directory.group_renamed");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn remove_group(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path(group): Path<String>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    ctx.backend.store.delete_group(&group)?;
    tracing::info!(target: "audit", group = %group, "directory.group_removed");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn set_member(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((group, person)): Path<(String, String)>,
    Json(joined): Json<Joined>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    let user = UserId(person);
    let store = &ctx.backend.store;
    store.user(&user)?.ok_or_else(crate::auth::no_person)?;
    let role = GroupRole::parse(&joined.role).ok_or_else(bad_role)?;
    store.set_member(&group, &user, role)?;
    tracing::info!(target: "audit", group = %group, user = %user, role = role.key(), "directory.member_set");
    Ok(reply(document(&ctx, &me)?))
}

pub async fn remove_member(
    State(ctx): State<Ctx>,
    Extension(me): Extension<Principal>,
    Path((group, person)): Path<(String, String)>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    let user = UserId(person);
    ctx.backend.store.remove_member(&group, &user)?;
    tracing::info!(target: "audit", group = %group, user = %user, "directory.member_removed");
    Ok(reply(document(&ctx, &me)?))
}
