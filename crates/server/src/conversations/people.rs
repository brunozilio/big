use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use domain::principal::Principal;
use orchestrator::Talker;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, Shared};

pub fn agent(found: &Talker) -> Value {
    let card = &found.card;
    let avatar = match (&card.shape, &card.color) {
        (Some(shape), Some(color)) => json!({ "kind": "agent", "shape": shape, "color": color }),
        _ => Value::Null,
    };
    json!({
        "id": card.id, "kind": "agent", "name": card.name, "about": found.about, "avatar": avatar, "agent": true,
    })
}

pub fn talker(shared: &Shared, name: &str) -> ApiResult<String> {
    let found = shared.backend.orchestrator.talker(name).map(|found| found.card.id);
    found.ok_or_else(|| ApiError::bad(said("There is no such agent.", "No existe ese agente.", "Não há esse agente.")))
}

pub async fn contacts(State(ctx): State<Ctx>, Extension(_): Extension<Principal>) -> ApiResult<Response> {
    let agents: Vec<Value> = ctx.backend.orchestrator.talkers().iter().map(agent).collect();
    let label = said("Agents", "Agentes", "Agentes").in_language(ctx.language());
    Ok(reply(json!([{ "key": "agent", "label": label, "contacts": agents }])))
}
