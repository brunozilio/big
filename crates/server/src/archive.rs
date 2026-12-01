use axum::extract::{Path, State};
use axum::response::Response;
use domain::board::Group;
use domain::workflow::ItemId;

use crate::error::{ApiError, ApiResult, Spoken, done, said};
use crate::marks::now_ms;
use crate::state::{Ctx, Shared};

fn unknown() -> Spoken {
    said("There is no such item.", "No existe ese ítem.", "Não há esse item.")
}

fn delivered(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    let summary = shared.backend.orchestrator.summary(id)?.ok_or_else(|| ApiError::missing(unknown()))?;
    if summary.group == Group::Delivered {
        return Ok(());
    }
    Err(ApiError::bad(said(
        "Only delivered items can be archived.",
        "Solo se puede archivar lo que ya se entregó.",
        "Só dá para arquivar o que já foi entregue.",
    )))
}

fn told(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    if let Some(item) = crate::items::changed(shared, id)? {
        shared.live.item(item);
    }
    Ok(())
}

pub fn put(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    delivered(shared, id)?;
    put_away(shared, id)
}

pub fn put_away(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    shared.backend.store.archive_item(id.as_str(), now_ms())?;
    told(shared, id)
}

pub fn take_back(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    if shared.backend.orchestrator.summary(id)?.is_none() {
        return Err(ApiError::missing(unknown()));
    }
    shared.backend.store.unarchive_item(id.as_str())?;
    told(shared, id)
}

pub async fn archive(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    put(&ctx, &ItemId::from(id.as_str()))?;
    Ok(done())
}

pub async fn unarchive(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    take_back(&ctx, &ItemId::from(id.as_str()))?;
    Ok(done())
}
