use axum::extract::State;
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::Principal;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, said};
use crate::state::{Ctx, Shared};

#[derive(Debug, Deserialize)]
pub struct Wanted {
    #[serde(default)]
    agent: Option<String>,
    first: Value,
}

fn talking(shared: &Shared, agent: Option<&str>, first: &Value) -> ApiResult<Value> {
    let within = crate::items::within(first["application"].as_str());
    let workflow = shared.backend.orchestrator.aside_workflow(&within).ok_or_else(|| {
        ApiError::bad(said(
            "No workflow holds conversations.",
            "Ningún workflow mantiene conversaciones.",
            "Nenhum workflow mantém conversas.",
        ))
    })?;
    let mut body = first.clone();
    body["workflow"] = json!(workflow);
    if let Some(agent) = agent {
        body["agent"] = json!(agent);
    }
    Ok(body)
}

fn from_outside(first: &Value) -> bool {
    first["sources"].as_array().is_some_and(|sources| !sources.is_empty())
}

pub async fn start(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(wanted): Json<Wanted>,
) -> ApiResult<Response> {
    let Wanted { agent, first } = wanted;
    if !first.is_object() {
        return Err(ApiError::bad(said("Write the message.", "Escribe el mensaje.", "Escreva a mensagem.")));
    }
    let task = agent.is_none() && from_outside(&first);
    let body = if task { first } else { talking(&ctx, agent.as_deref(), &first)? };
    let id = crate::items::created(&ctx, &person, &body).await?;
    crate::items::tell(&ctx, &id)?;
    super::told(&ctx, &person, &super::of_item(id.as_str()))
}
