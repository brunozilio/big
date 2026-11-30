use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::Principal;
use domain::workflow::ItemId;
use orchestrator::Answer;
use serde_json::Value;

use super::answer::guard_wait;
use crate::error::{ApiError, ApiResult, done, said};
use crate::state::Ctx;

pub async fn human(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((id, step)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let id = ItemId::from(id);
    let action = body["action"].as_str().filter(|action| !action.is_empty());
    let action = action.ok_or_else(|| ApiError::bad(said("Say the action.", "Indica la acción.", "Diga a ação.")))?;
    let payload = body["payload"].clone();
    let asked = body["asked"].as_str();
    guard_wait(&ctx, &person, (&id, &step), asked)?;
    let by = [person.name.trim(), person.email.trim()].into_iter().find(|name| !name.is_empty()).unwrap_or("human");
    ctx.backend.orchestrator.answer(&id, &Answer { step: &step, asked, action, payload: &payload, by })?;
    if let Err(error) = ctx.backend.store.release_inbox(&super::wait_id(&id, &step), None) {
        tracing::warn!(%error, "the claim of an answered step could not be dropped");
    }
    Ok(done())
}
