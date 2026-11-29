use axum::Json;
use axum::Extension;
use axum::extract::{Path, State};
use axum::response::Response;
use domain::principal::{Principal, UserId};
use domain::tenancy::{Owner, TeamRole};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::Ctx;

#[derive(Deserialize)]
pub struct NewTeam {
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

fn unknown_team() -> ApiError {
    ApiError::missing(said("There is no such team.", "No existe ese equipo.", "Não existe esse time."))
}

fn bad_id() -> ApiError {
    ApiError::bad(said(
        "The id may only have letters, digits, - and _.",
        "El id solo puede tener letras, números, - y _.",
        "O id só pode ter letras, números, - e _.",
    ))
}

fn team_json(ctx: &Ctx, id: &str, name: &str) -> ApiResult<Value> {
    let members: Vec<Value> = ctx
        .backend
        .store
        .team_members(id)?
        .into_iter()
        .map(|(user, role)| json!({ "user": user.as_str(), "role": role.key() }))
        .collect();
    let grants_to: Vec<String> = ctx.backend.store.grants_from(&Owner::Team(id.to_owned()).key())?;
    Ok(json!({ "id": id, "name": name, "members": members, "grantsTo": grants_to }))
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let store = &ctx.backend.store;
    let access = crate::scope::access_of(&ctx, &person)?;
    let mut teams = Vec::new();
    for (id, name) in store.team_names()? {
        if access.org_admin || access.can_use(&Owner::Team(id.clone())) {
            teams.push(team_json(&ctx, &id, &name)?);
        }
    }
    let accounts: Vec<Value> = if access.org_admin {
        store.service_accounts()?.into_iter().map(|(key, owner)| json!({ "key": key, "owner": owner })).collect()
    } else {
        Vec::new()
    };
    Ok(reply(json!({ "teams": teams, "serviceAccounts": accounts })))
}

pub async fn create(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(new): Json<NewTeam>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    if !valid_id(&new.id) {
        return Err(bad_id());
    }
    let name = named(&new.name)?;
    ctx.backend.store.create_team(&new.id, name)?;
    tracing::info!(target: "audit", team = %new.id, "teams.created");
    Ok(reply(team_json(&ctx, &new.id, name)?))
}

fn named(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad(said("The team needs a name.", "El equipo necesita un nombre.", "O time precisa de um nome.")));
    }
    Ok(name)
}

pub async fn rename(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(team): Path<String>,
    Json(renamed): Json<Renamed>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    team_name(&ctx, &team)?;
    let name = named(&renamed.name)?;
    ctx.backend.store.rename_team(&team, name)?;
    tracing::info!(target: "audit", team = %team, "teams.renamed");
    Ok(reply(team_json(&ctx, &team, name)?))
}

pub async fn remove(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(team): Path<String>,
) -> ApiResult<Response> {
    if !crate::scope::is_admin(&ctx, &person) {
        return Err(crate::scope::admin_only());
    }
    team_name(&ctx, &team)?;
    ctx.backend.store.delete_team(&team)?;
    tracing::info!(target: "audit", team = %team, "teams.deleted");
    Ok(done())
}

fn can_manage_team(ctx: &Ctx, person: &Principal, team: &str) -> ApiResult<()> {
    if crate::scope::access_of(ctx, person)?.can_manage(&Owner::Team(team.to_owned())) {
        Ok(())
    } else {
        Err(crate::scope::not_allowed())
    }
}

fn team_name(ctx: &Ctx, team: &str) -> ApiResult<()> {
    if ctx.backend.store.team_names()?.iter().any(|(id, _)| id == team) { Ok(()) } else { Err(unknown_team()) }
}

pub async fn set_member(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((team, user)): Path<(String, String)>,
    Json(membership): Json<Membership>,
) -> ApiResult<Response> {
    team_name(&ctx, &team)?;
    can_manage_team(&ctx, &person, &team)?;
    let role = TeamRole::parse(&membership.role).ok_or_else(|| {
        ApiError::bad(said("The role must be lead or member.", "El rol debe ser lead o member.", "O papel precisa ser lead ou member."))
    })?;
    ctx.backend.store.set_member(&team, &UserId(user.clone()), role)?;
    tracing::info!(target: "audit", team = %team, user = %user, role = role.key(), "teams.member_set");
    Ok(reply(team_json(&ctx, &team, &team_label(&ctx, &team)?)?))
}

pub async fn remove_member(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((team, user)): Path<(String, String)>,
) -> ApiResult<Response> {
    team_name(&ctx, &team)?;
    can_manage_team(&ctx, &person, &team)?;
    ctx.backend.store.remove_member(&team, &UserId(user.clone()))?;
    tracing::info!(target: "audit", team = %team, user = %user, "teams.member_removed");
    Ok(done())
}

fn team_label(ctx: &Ctx, team: &str) -> ApiResult<String> {
    Ok(ctx.backend.store.team_names()?.into_iter().find(|(id, _)| id == team).map(|(_, name)| name).unwrap_or_default())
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
        ApiError::bad(said("The owner must be the organization or a team.", "El dueño debe ser la organización o un equipo.", "O dono precisa ser a organização ou um time."))
    })?;
    if let Owner::Team(team) = &owner {
        team_name(&ctx, team)?;
    }
    ctx.backend.store.set_service_owner(&account.key, &owner.key())?;
    tracing::info!(target: "audit", account = %account.key, owner = %owner.key(), "service_accounts.owner_set");
    Ok(done())
}

fn grantee_of(ctx: &Ctx, team: &str, to: &str) -> ApiResult<String> {
    team_name(ctx, team)?;
    team_name(ctx, to)?;
    if team == to {
        return Err(ApiError::bad(said(
            "A team already uses its own assets.",
            "Un equipo ya usa sus activos.",
            "Um time já usa seus ativos.",
        )));
    }
    Ok(Owner::Team(to.to_owned()).key())
}

pub async fn grant(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((team, to)): Path<(String, String)>,
) -> ApiResult<Response> {
    can_manage_team(&ctx, &person, &team)?;
    let grantee = grantee_of(&ctx, &team, &to)?;
    ctx.backend.store.grant(&Owner::Team(team.clone()).key(), &grantee)?;
    tracing::info!(target: "audit", team = %team, to = %to, "teams.granted");
    Ok(reply(team_json(&ctx, &team, &team_label(&ctx, &team)?)?))
}

pub async fn revoke(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((team, to)): Path<(String, String)>,
) -> ApiResult<Response> {
    can_manage_team(&ctx, &person, &team)?;
    let grantee = Owner::Team(to.clone()).key();
    ctx.backend.store.revoke(&Owner::Team(team.clone()).key(), &grantee)?;
    tracing::info!(target: "audit", team = %team, to = %to, "teams.revoked");
    Ok(done())
}
