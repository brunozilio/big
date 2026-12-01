use std::sync::{Mutex, PoisonError, Weak};

use domain::principal::{LOCAL_USER, Principal, UserId};
use domain::workflow::WorkItem;
use domain::workflow::desk::{Desk, Opened, Opening};
use serde_json::{Value, json};

use crate::error::{ApiResult, said};
use crate::state::{Ctx, Shared};

static HELD: Mutex<Option<(Weak<Shared>, tokio::runtime::Handle)>> = Mutex::new(None);

pub fn install(ctx: &Ctx) {
    let held = (std::sync::Arc::downgrade(ctx), tokio::runtime::Handle::current());
    *HELD.lock().unwrap_or_else(PoisonError::into_inner) = Some(held);
}

fn held() -> Result<(Ctx, tokio::runtime::Handle), String> {
    let kept = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let (ctx, runtime) = kept.as_ref().ok_or("no task can be opened here")?;
    Ok((ctx.upgrade().ok_or("the server is closing")?, runtime.clone()))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ConversationDesk;

fn person(shared: &Shared, asker: &str) -> ApiResult<Principal> {
    let user = UserId(asker.to_owned());
    if asker == LOCAL_USER {
        return Ok(Principal::local(brand::auth::LOCAL_EMAIL.trim()));
    }
    let known = shared.backend.store.user(&user)?;
    known.ok_or_else(|| {
        crate::error::ApiError::missing(said(
            "There is no such person.",
            "No existe esa persona.",
            "Não há essa pessoa.",
        ))
    })
}

fn talk(shared: &Shared, session: &str) -> ApiResult<Option<WorkItem>> {
    let talks = |item: &WorkItem| {
        let within = json!({ "application": item.input["application"] });
        shared.backend.orchestrator.aside(&item.workflow, &within)
            && orchestrator::talk_sessions(item).iter().any(|found| found == session)
    };
    Ok(shared.backend.store.active_items()?.into_iter().find(talks))
}

fn asked(talk: &WorkItem, opening: &Opening) -> Value {
    let application = opening.application.clone().map(Value::from);
    let application = application.unwrap_or_else(|| talk.input["application"]["id"].clone());
    json!({
        "text": format!("{}\n\n{}", opening.title, opening.description).trim(),
        "application": application, "model": talk.input["model"], "effort": talk.input["effort"],
        "attachments": [],
    })
}

async fn open(ctx: Ctx, asker: String, session: String, opening: Opening) -> Result<Opened, String> {
    let told = |error: crate::error::ApiError| error.told(ctx.language());
    let talk = talk(&ctx, &session).map_err(told)?.ok_or("only a conversation opens tasks")?;
    let creator = talk.input["creator"].as_str().unwrap_or(LOCAL_USER);
    if creator != asker {
        return Err("this conversation belongs to someone else".into());
    }
    let person = person(&ctx, creator).map_err(told)?;
    let within = super::of_item(talk.id.as_str());
    let made = crate::items::created_within(&ctx, &person, &asked(&talk, &opening), Some(&within)).await;
    let id = made.map_err(told)?;
    if let Some(item) = crate::items::changed(&ctx, &id).map_err(told)? {
        ctx.live.item(item);
    }
    super::told(&ctx, &person, &within).map_err(told)?;
    let workflow = ctx.backend.store.item(&id).map_err(|error| error.to_string())?.map(|item| item.workflow);
    Ok(Opened { id: id.as_str().to_owned(), title: opening.title, workflow: workflow.unwrap_or_default() })
}

impl Desk for ConversationDesk {
    fn open(&self, asker: &str, session: &str, opening: &Opening) -> Result<Opened, String> {
        let (ctx, runtime) = held()?;
        let opening = open(ctx, asker.to_owned(), session.to_owned(), opening.clone());
        std::thread::scope(|scope| {
            scope.spawn(|| runtime.block_on(opening)).join().unwrap_or_else(|_| Err("the task was not opened".into()))
        })
    }
}
