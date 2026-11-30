use std::sync::Arc;

use app::ModelProvider;
use axum::Extension;
use axum::extract::{Path, State};
use axum::response::Response;
use domain::principal::Principal;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::{Ctx, Shared};

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(ApiError::failed)?
}

fn listing(shared: &Shared) -> Value {
    let found = shared.backend.client.local_models(shared.language());
    let locals: Vec<Value> = found
        .iter()
        .map(|(provider, local)| {
            json!({
                "provider": provider.id(), "key": local.key, "name": local.name, "detail": local.detail,
                "state": local.state, "reason": local.reason, "received": local.received,
                "total": local.total, "bytes": local.bytes, "run": local.run,
            })
        })
        .collect();
    json!({ "locals": locals })
}

fn known(shared: &Shared, provider: &str, key: &str) -> ApiResult<ModelProvider> {
    let found = shared.backend.client.local_models(shared.language());
    let held = found.into_iter().find(|(held, local)| held.id() == provider && local.key == key);
    held.map(|(held, _)| held).ok_or_else(|| {
        ApiError::missing(said("There is no such model here.", "No existe ese modelo aquí.", "Não há esse modelo aqui."))
    })
}

fn admin(shared: &Shared, person: &Principal) -> ApiResult<()> {
    if crate::scope::is_admin(shared, person) { Ok(()) } else { Err(crate::scope::admin_only()) }
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    Ok(reply(blocking(move || Ok(listing(&shared))).await?))
}

pub async fn resume(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((provider, key)): Path<(String, String)>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed = blocking(move || {
        let provider = known(&shared, &provider, &key)?;
        shared.backend.client.resume_local(provider, &key).map_err(ApiError::upstream)?;
        Ok(listing(&shared))
    });
    Ok(reply(listed.await?))
}

pub async fn remove(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((provider, key)): Path<(String, String)>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    blocking(move || {
        let provider = known(&shared, &provider, &key)?;
        shared.backend.client.remove_local(provider, &key).map_err(ApiError::upstream)
    })
    .await?;
    let shared = Arc::clone(&ctx);
    let _ = tokio::task::spawn_blocking(move || crate::connections::announce(&shared)).await;
    Ok(done())
}
