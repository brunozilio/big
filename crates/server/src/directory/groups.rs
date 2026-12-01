use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::Json;
use domain::principal::UserId;
use domain::tenancy::GroupRole;
use serde::Deserialize;
use serde_json::{Value, json};
use store::groups::Group;

use super::{Asked, named, page_json};
use crate::error::{ApiResult, done, json as reply};
use crate::groups::{bad_role, known_group, unknown_group};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

#[derive(Deserialize)]
pub struct Joined {
    role: String,
}

fn shown(group: &Group) -> Value {
    json!({ "id": group.id, "name": group.name, "logo": crate::group_logo::route(group) })
}

fn group_reply(ctx: &Ctx, id: &str) -> ApiResult<Response> {
    Ok(reply(shown(&ctx.backend.store.group(id)?.ok_or_else(unknown_group)?)))
}

pub async fn groups(State(ctx): State<Ctx>, Query(asked): Query<Asked>) -> ApiResult<Response> {
    Ok(page_json(ctx.backend.store.groups_page(asked.groups(), &asked.search()?)?, shown))
}

pub async fn group(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    group_reply(&ctx, &id)
}

pub async fn create_group(
    State(ctx): State<Ctx>,
    Json(new): Json<Named>,
) -> ApiResult<Response> {
    let id = ctx.backend.store.create_named_group(named(&new.name)?)?;
    tracing::info!(target: "audit", group = %id, "directory.group_created");
    group_reply(&ctx, &id)
}

pub async fn rename_group(
    State(ctx): State<Ctx>,
    Path(group): Path<String>,
    Json(renamed): Json<Named>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    ctx.backend.store.rename_group(&group, named(&renamed.name)?)?;
    tracing::info!(target: "audit", group = %group, "directory.group_renamed");
    group_reply(&ctx, &group)
}

pub async fn remove_group(
    State(ctx): State<Ctx>,
    Path(group): Path<String>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    ctx.backend.store.delete_group(&group)?;
    tracing::info!(target: "audit", group = %group, "directory.group_removed");
    Ok(done())
}

pub async fn set_member(
    State(ctx): State<Ctx>,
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
    Ok(done())
}

pub async fn remove_member(
    State(ctx): State<Ctx>,
    Path((group, person)): Path<(String, String)>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    let user = UserId(person);
    ctx.backend.store.remove_member(&group, &user)?;
    tracing::info!(target: "audit", group = %group, user = %user, "directory.member_removed");
    Ok(done())
}
