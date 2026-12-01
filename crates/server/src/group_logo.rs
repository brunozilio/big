use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use domain::principal::Principal;
use serde_json::Value;
use store::groups::Group;

use crate::error::{ApiError, ApiResult, said};
use crate::groups::{known_group, unknown_group};
use crate::state::Ctx;

const TAG_LETTERS: usize = 16;

pub fn route(group: &Group) -> Option<String> {
    group.logo.as_ref().map(|tag| format!("/api/groups/{}/logo?v={tag}", group.id))
}

fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn most() -> usize {
    brand::directory::LOGO_MOST_KB.trim().parse::<usize>().unwrap_or(0).saturating_mul(1024)
}

fn refused() -> ApiError {
    ApiError::bad(said(
        "Choose a smaller PNG, JPEG or WebP image.",
        "Elige una imagen PNG, JPEG o WebP más pequeña.",
        "Escolha uma imagem PNG, JPEG ou WebP menor.",
    ))
}

fn read(given: &str) -> Option<Vec<u8>> {
    let (_, data) = given.split_once(";base64,")?;
    let bytes = STANDARD.decode(data).ok()?;
    (bytes.len() <= most() && kind(&bytes).is_some()).then_some(bytes)
}

pub async fn put(State(ctx): State<Ctx>, Path(group): Path<String>, Json(body): Json<Value>) -> ApiResult<Response> {
    known_group(&ctx, &group)?;
    match &body["logo"] {
        Value::Null => ctx.backend.store.set_group_logo(&group, None)?,
        Value::String(given) => {
            let bytes = read(given).ok_or_else(refused)?;
            let digest = platform::crypto::hex(&platform::crypto::sha256(&bytes));
            let tag: String = digest.chars().take(TAG_LETTERS).collect();
            ctx.backend.store.set_group_logo(&group, Some((&tag, &STANDARD.encode(&bytes))))?;
        }
        _ => return Err(refused()),
    }
    tracing::info!(target: "audit", group = %group, "directory.group_logo_set");
    crate::directory::group(State(ctx), Path(group)).await
}

pub async fn get(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(group): Path<String>,
) -> ApiResult<Response> {
    let access = crate::scope::access_of(&ctx, &person)?;
    if !access.org_admin && !access.memberships.iter().any(|held| held.group == group) {
        return Err(unknown_group());
    }
    let kept = ctx.backend.store.group_logo(&group)?.and_then(|data| STANDARD.decode(data).ok());
    let bytes = kept.ok_or_else(unknown_group)?;
    let mime = kind(&bytes).ok_or_else(unknown_group)?;
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, bytes).into_response())
}
