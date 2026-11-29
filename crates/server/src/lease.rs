use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};

use crate::error::ApiResult;
use crate::state::Ctx;

pub fn route() -> String {
    format!("{}{{token}}", orchestrator::LEASE_CALLBACK_PATH)
}

pub async fn callback(State(ctx): State<Ctx>, Path(token): Path<String>) -> ApiResult<Response> {
    let answer = ctx.backend.orchestrator.lease_callback(&token).await?;
    Ok(([(header::CONTENT_TYPE, answer.kind)], answer.body).into_response())
}
