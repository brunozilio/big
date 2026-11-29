use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::error::{ApiError, ApiResult, json as reply, said};

pub const LIST: &str = "/api/ui/modules";

pub fn url_of(module: &orchestrator::ui_modules::UiModule) -> String {
    format!("{LIST}/{}/{}", module.layer, module.path)
}

pub async fn list() -> ApiResult<Response> {
    let modules: Vec<_> = orchestrator::ui_modules::ui_modules()
        .iter()
        .map(|module| json!({ "id": format!("{}/{}", module.layer, module.path), "url": url_of(module) }))
        .collect();
    Ok(reply(json!(modules)))
}

pub async fn module(Path((layer, path)): Path<(String, String)>) -> ApiResult<Response> {
    let missing = || ApiError::missing(said("There is no such page module.", "No existe ese módulo de página.", "Não há esse módulo de página."));
    let code = orchestrator::ui_modules::ui_module(&layer, &path).ok_or_else(missing)?.map_err(ApiError::failed)?;
    let headers = [
        (CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (CACHE_CONTROL, "no-store"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, code).into_response())
}
