mod roles;

pub use roles::{assign, roles};

use axum::extract::{Path, State};
use axum::response::Response;
use domain::principal::UserId;
use serde_json::{Value, json};

use crate::error::{ApiResult, done};
use crate::roles::{ASSIGNED, Grant, SSO};
use crate::state::Ctx;

pub fn standing_json(ctx: &Ctx, user: &UserId, email: &str) -> ApiResult<Value> {
    let held = ctx.backend.store.roles_of(user)?;
    let from = |source: &str| -> Vec<String> {
        held.iter().filter(|role| role.source == source).map(|role| role.role.clone()).collect()
    };
    let all: Vec<String> = held.iter().map(|role| role.role.clone()).collect();
    let listed = crate::scope::admins().iter().any(|admin| admin == email);
    let standing = crate::roles::standing_from(crate::roles::roles(), listed, &all);
    Ok(json!({
        "admin": standing.grants.has(Grant::Admin),
        "listedAdmin": listed,
        "roles": standing.roles,
        "assigned": from(ASSIGNED),
        "sso": from(SSO),
    }))
}

pub async fn sign_out(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    let closed = ctx.backend.store.close_sessions_of(&UserId(id.clone()))?;
    tracing::info!(target: "audit", user = %id, closed, "auth.signed_out_by_admin");
    Ok(done())
}
