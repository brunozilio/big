pub(crate) mod desk;
mod people;
mod said;
mod start;
mod view;

pub use desk::{ConversationDesk, install};
pub use people::{contacts, talker};
pub use said::{Said, by_person, last};
pub use start::start;

use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::Principal;
use domain::workflow::ItemId;
use serde::Deserialize;
use serde_json::{Value, json};
use store::ConversationMarked;

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::marks::now_ms;
use crate::state::{Ctx, Shared};

const TASK: &str = "t-";

#[derive(Debug, Deserialize)]
pub struct Change {
    pinned: Option<bool>,
    muted: Option<bool>,
    archived: Option<bool>,
}

fn unknown() -> ApiError {
    ApiError::missing(said("There is no such conversation.", "No existe esa conversación.", "Não há essa conversa."))
}

pub fn of_item(item: &str) -> String {
    format!("{TASK}{item}")
}

pub fn item_of(conversation: &str) -> Option<ItemId> {
    conversation.strip_prefix(TASK).filter(|id| !id.is_empty()).map(ItemId::from)
}

fn mine(shared: &Shared, person: &Principal) -> ApiResult<Vec<Value>> {
    Ok(crate::items::all(shared)?.into_iter().filter(|item| item["creator"] == person.owner()).collect())
}

fn task(shared: &Shared, person: &Principal, conversation: &str) -> ApiResult<Value> {
    let id = item_of(conversation).ok_or_else(unknown)?;
    let found = mine(shared, person)?.into_iter().find(|item| item["id"] == id.as_str());
    found.ok_or_else(unknown)
}

fn shown(shared: &Shared, person: &Principal, item: &Value) -> ApiResult<Value> {
    Ok(view::Shown::load(shared, person)?.conversation(item))
}

pub async fn inbox(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let shown = view::Shown::load(&ctx, &person)?;
    let items: Vec<Value> = mine(&ctx, &person)?.into_iter().filter(|item| shown.listed(item)).collect();
    let conversations: Vec<Value> = items.iter().map(|item| shown.conversation(item)).collect();
    let sections = shown.sections(&items, ctx.language());
    Ok(reply(json!({ "conversations": conversations, "sections": sections })))
}

pub async fn thread(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let item = task(&ctx, &person, &id)?;
    let conversation = shown(&ctx, &person, &item)?;
    let messages = vec![conversation["last"].clone()];
    Ok(reply(json!({ "conversation": conversation, "messages": messages })))
}

fn archive(shared: &Shared, item: &Value, archived: bool) -> ApiResult<()> {
    let id = ItemId::from(item["id"].as_str().unwrap_or_default());
    if archived && item["aside"] == true {
        return crate::archive::put_away(shared, &id);
    }
    if archived { crate::archive::put(shared, &id) } else { crate::archive::take_back(shared, &id) }
}

pub async fn change(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
    Json(change): Json<Change>,
) -> ApiResult<Response> {
    let item = task(&ctx, &person, &id)?;
    if let Some(archived) = change.archived {
        archive(&ctx, &item, archived)?;
    }
    if change.pinned.is_some() || change.muted.is_some() {
        let marked = ConversationMarked { pinned: change.pinned, muted: change.muted, read: None };
        ctx.backend.store.mark_conversation(&person.user, &id, marked)?;
    }
    told(&ctx, &person, &id)
}

pub async fn read(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    task(&ctx, &person, &id)?;
    let marked = ConversationMarked { read: Some(now_ms()), ..ConversationMarked::default() };
    ctx.backend.store.mark_conversation(&person.user, &id, marked)?;
    told(&ctx, &person, &id)?;
    Ok(done())
}

fn told(shared: &Shared, person: &Principal, id: &str) -> ApiResult<Response> {
    let conversation = shown(shared, person, &task(shared, person, id)?)?;
    shared.live.conversation(person.owner(), conversation.clone());
    Ok(reply(conversation))
}
