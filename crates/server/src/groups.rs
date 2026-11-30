use axum::Json;
use axum::Extension;
use axum::extract::{Path, State};
use axum::response::Response;
use domain::principal::{Principal, UserId};
use domain::tenancy::{Owner, GroupRole};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct NewGroup {
    id: String,
    name: String,
}

#[derive(Deserialize)]
pub struct Renamed {
    name: String,
}

#[derive(Deserialize)]
pub struct Membership {
    role: String,
}

#[derive(Deserialize)]
pub struct ServiceOwner {
    key: String,
    owner: String,
}

fn valid_id(text: &str) -> bool {
    (1..=64).contains(&text.chars().count()) && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn unknown_group() -> ApiError {
    ApiError::missing(said("There is no such group.", "No existe ese grupo.", "Não existe esse grupo."))
}

pub(crate) fn bad_role() -> ApiError {
    ApiError::bad(said("The role must be lead or member.", "El rol debe ser lead o member.", "O papel precisa ser lead ou member."))
}

fn bad_id() -> ApiError {
    ApiError::bad(said(
        "The id may only have letters, digits, - and _.",
        "El id solo puede tener letras, números, - y _.",
        "O id só pode ter letras, números, - e _.",
    ))
}

fn group_json(ctx: &Ctx, id: &str, name: &str) -> ApiResult<Value> {
    let members: Vec<Value> = ctx
        .backend
        .store
        .group_members(id)?
        .into_iter()
        .map(|(user, role)| json!({ "user": user.as_str(), "role": role.key() }))
        .collect();
    let grants_to: Vec<String> = ctx.backend.store.grants_from(&Owner::Group(id.to_owned()).key())?;
    Ok(json!({ "id": id, "name": name, "members": members, "grantsTo": grants_to }))
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let store = &ctx.backend.store;
    let access = crate::scope::access_of(&ctx, &person)?;
    let mut groups = Vec::new();
    for (id, name) in store.group_names()? {
        if access.org_admin || access.can_use(&Owner::Group(id.clone())) {
            groups.push(group_json(&ctx, &id, &name)?);
        }
    }
    let accounts: Vec<Value> = if access.org_admin {
        store.service_accounts()?.into_iter().map(|(key, owner)| json!({ "key": key, "owner": owner })).collect()
    } else {
        Vec::new()
    };
    Ok(reply(json!({ "groups": groups, "serviceAccounts": accounts })))
}

pub async fn create(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(new): Json<NewGroup>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    if !valid_id(&new.id) {
        return Err(bad_id());
    }
    let name = named(&new.name)?;
    ctx.backend.store.create_group(&new.id, name)?;
    tracing::info!(target: "audit", group = %new.id, "groups.created");
    Ok(reply(group_json(&ctx, &new.id, name)?))
}

fn named(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad(said("The group needs a name.", "El grupo necesita un nombre.", "O grupo precisa de um nome.")));
    }
    Ok(name)
}

pub async fn rename(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(group): Path<String>,
    Json(renamed): Json<Renamed>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    known_group(&ctx, &group)?;
    let name = named(&renamed.name)?;
    ctx.backend.store.rename_group(&group, name)?;
    tracing::info!(target: "audit", group = %group, "groups.renamed");
    Ok(reply(group_json(&ctx, &group, name)?))
}

pub async fn remove(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(group): Path<String>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    known_group(&ctx, &group)?;
    ctx.backend.store.delete_group(&group)?;
    tracing::info!(target: "audit", group = %group, "groups.deleted");
    Ok(done())
}

fn can_manage_group(ctx: &Ctx, person: &Principal, group: &str) -> ApiResult<()> {
    if crate::scope::access_of(ctx, person)?.can_manage(&Owner::Group(group.to_owned())) {
        Ok(())
    } else {
        Err(crate::scope::not_allowed())
    }
}

pub(crate) fn known_group(ctx: &Ctx, group: &str) -> ApiResult<()> {
    if ctx.backend.store.group_names()?.iter().any(|(id, _)| id == group) { Ok(()) } else { Err(unknown_group()) }
}

pub async fn set_member(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((group, user)): Path<(String, String)>,
    Json(membership): Json<Membership>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    can_manage_group(&ctx, &person, &group)?;
    let role = GroupRole::parse(&membership.role).ok_or_else(bad_role)?;
    ctx.backend.store.set_member(&group, &UserId(user.clone()), role)?;
    tracing::info!(target: "audit", group = %group, user = %user, role = role.key(), "groups.member_set");
    Ok(reply(group_json(&ctx, &group, &group_label(&ctx, &group)?)?))
}

pub async fn remove_member(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((group, user)): Path<(String, String)>,
) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    can_manage_group(&ctx, &person, &group)?;
    ctx.backend.store.remove_member(&group, &UserId(user.clone()))?;
    tracing::info!(target: "audit", group = %group, user = %user, "groups.member_removed");
    Ok(done())
}

fn group_label(ctx: &Ctx, group: &str) -> ApiResult<String> {
    Ok(ctx.backend.store.group_names()?.into_iter().find(|(id, _)| id == group).map(|(_, name)| name).unwrap_or_default())
}

pub async fn assign_service(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(account): Json<ServiceOwner>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    let owner = Owner::parse(&account.owner).filter(|owner| !matches!(owner, Owner::Service(_))).ok_or_else(|| {
        ApiError::bad(said("The owner must be the organization or a group.", "El dueño debe ser la organización o un grupo.", "O dono precisa ser a organização ou um grupo."))
    })?;
    if let Owner::Group(group) = &owner {
        known_group(&ctx, group)?;
    }
    ctx.backend.store.set_service_owner(&account.key, &owner.key())?;
    tracing::info!(target: "audit", account = %account.key, owner = %owner.key(), "service_accounts.owner_set");
    Ok(done())
}

fn grantee_of(ctx: &Ctx, group: &str, to: &str) -> ApiResult<String> {
    known_group(ctx, group)?;
    known_group(ctx, to)?;
    if group == to {
        return Err(ApiError::bad(said(
            "A group already uses its own assets.",
            "Un grupo ya usa sus activos.",
            "Um grupo já usa seus ativos.",
        )));
    }
    Ok(Owner::Group(to.to_owned()).key())
}

pub async fn grant(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((group, to)): Path<(String, String)>,
) -> ApiResult<Response> {
    can_manage_group(&ctx, &person, &group)?;
    let grantee = grantee_of(&ctx, &group, &to)?;
    ctx.backend.store.grant(&Owner::Group(group.clone()).key(), &grantee)?;
    tracing::info!(target: "audit", group = %group, to = %to, "groups.granted");
    Ok(reply(group_json(&ctx, &group, &group_label(&ctx, &group)?)?))
}

pub async fn revoke(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((group, to)): Path<(String, String)>,
) -> ApiResult<Response> {
    can_manage_group(&ctx, &person, &group)?;
    let grantee = Owner::Group(to.clone()).key();
    ctx.backend.store.revoke(&Owner::Group(group.clone()).key(), &grantee)?;
    tracing::info!(target: "audit", group = %group, to = %to, "groups.revoked");
    Ok(done())
}
