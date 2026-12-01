use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use domain::mail::{Letter, Mail as _, Outgoing};
use domain::principal::Principal;
use domain::workflow::ItemId;
use domain::workflow::ledger::title_of;
use orchestrator::mail::{Post, Waking};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::sessions::{Turn, blocking};
use crate::state::Ctx;

const POLL: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(60);

pub const WAKE: &str = "wake:";

fn begun(ctx: &Ctx, waking: &Waking, letters: &[Letter]) -> ApiResult<()> {
    let session = waking.session.as_str();
    let notices: Vec<domain::inbox::Notice> = letters.iter().map(Letter::notice).collect();
    let text = domain::inbox::as_message(&notices);
    let from = notices.first().map(|notice| notice.source.clone());
    let (model, effort) = crate::sessions::last_used(ctx, session)?;
    orchestrator::mail::exposed(session, letters).map_err(ApiError::failed)?;
    crate::sessions::turn(ctx, session, Turn { text: &text, marked: None, model, effort, from })
}

pub(crate) fn busy(ctx: &Ctx, session: &str) -> bool {
    ctx.chats.running(session)
        || crate::sessions::kept_away(ctx, session)
        || !crate::sessions::kernel_asks(ctx, session).is_empty()
        || ctx.backend.orchestrator.runs_session(session).unwrap_or(true)
}

enum Woken {
    Begun,
    Nothing,
    Refused,
}

fn wake(ctx: &Ctx, post: &Arc<Post>, waking: &Waking) -> Woken {
    let holder = uuid::Uuid::new_v4().to_string();
    let letters = post.taken(&waking.address, &holder);
    if letters.is_empty() {
        return Woken::Nothing;
    }
    if !post.may_wake(&waking.address) {
        post.released(&holder);
        return Woken::Refused;
    }
    match begun(ctx, waking, &letters) {
        Ok(()) => {
            let ids: Vec<String> = letters.into_iter().map(|letter| letter.id).collect();
            post.read(&holder, &ids);
            Woken::Begun
        }
        Err(error) => {
            tracing::warn!(session = %waking.session, error = %error.message, "a message could not wake its conversation");
            post.not_woken(&waking.address);
            post.released(&holder);
            Woken::Refused
        }
    }
}

fn tried(ctx: &Ctx, post: &Arc<Post>, waking: &Waking) -> store::Result<()> {
    if busy(ctx, &waking.session) {
        return Ok(());
    }
    let store = &ctx.backend.store;
    let (name, holder) = (format!("{WAKE}{}", waking.address), uuid::Uuid::new_v4().to_string());
    let hold = i64::try_from(RETRY.as_millis()).unwrap_or(i64::MAX);
    let Some(turn) = store.take_claim(&name, &holder, hold)? else { return Ok(()) };
    match wake(ctx, post, waking) {
        Woken::Begun | Woken::Nothing => store.release_claim(&turn),
        Woken::Refused => Ok(()),
    }
}

fn look(ctx: &Ctx) {
    if ctx.drain.began() {
        return;
    }
    ctx.chats.release_idle();
    crate::unheard::wake(ctx);
    let Some(post) = ctx.backend.orchestrator.post().cloned() else { return };
    let awaited = post.to_wake();
    if awaited.is_empty() {
        return;
    }
    let waits = match ctx.backend.store.live_claims(WAKE) {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "the conversations that wait to be woken could not be read");
            return;
        }
    };
    for waking in awaited {
        if waits.contains(&format!("{WAKE}{}", waking.address)) {
            continue;
        }
        if let Err(error) = tried(ctx, &post, &waking) {
            tracing::warn!(session = %waking.session, %error, "a conversation could not be woken now");
        }
    }
}

pub async fn wake_loop(ctx: Ctx) {
    loop {
        tokio::time::sleep(POLL).await;
        let looked = Arc::clone(&ctx);
        if let Err(error) = tokio::task::spawn_blocking(move || look(&looked)).await {
            tracing::error!(%error, "the conversations could not be looked at for messages");
        }
    }
}

fn missing() -> ApiError {
    ApiError::missing(said("There is no such task.", "No existe esa tarea.", "Essa tarefa não existe."))
}

fn title(ctx: &Ctx, address: &str) -> ApiResult<Option<String>> {
    Ok(ctx.backend.store.item(&ItemId::from(address))?.map(|item| title_of(&item)))
}

fn listed(ctx: &Ctx, person: &Principal, id: &str) -> ApiResult<Value> {
    let store = &ctx.backend.store;
    store.item(&ItemId::from(id))?.ok_or_else(missing)?;
    let blocked = store.blocked_messages(id)?;
    let now = store.clock()?;
    let mut channels: Vec<(String, Vec<Value>)> = Vec::new();
    for letter in store.messages_of(id)? {
        let mine = letter.sender == id;
        let other = if mine { letter.target.clone() } else { letter.sender.clone() };
        let told = json!({
            "id": letter.id, "mine": mine, "text": letter.text, "at": crate::marks::iso(letter.at),
            "replyTo": letter.reply_to, "by": letter.by, "state": state(&letter, now),
        });
        match channels.iter_mut().find(|(known, _)| *known == other) {
            Some((_, told_before)) => told_before.push(told),
            None => channels.push((other, vec![told])),
        }
    }
    for other in &blocked {
        if !channels.iter().any(|(known, _)| known == other) {
            channels.push((other.clone(), Vec::new()));
        }
    }
    let mut all = Vec::new();
    for (other, messages) in channels {
        let owner = crate::scope::item_owner(ctx, &other)?;
        let seen = match &owner {
            Some(owner) => !crate::scope::shared_mode() || crate::scope::may_see(ctx, person, owner)?,
            None => false,
        };
        let named = if seen { title(ctx, &other)?.unwrap_or_default() } else { String::new() };
        all.push(json!({
            "task": { "id": other, "title": named, "open": seen }, "blocked": blocked.contains(&other), "messages": messages,
        }));
    }
    Ok(json!({ "channels": all }))
}

fn state(letter: &store::Letter, now: i64) -> &str {
    if letter.state == "sent" && letter.expires < now { "expired" } else { &letter.state }
}

pub async fn list(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    Ok(reply(blocking(move || listed(&ctx, &person, &id)).await?))
}

fn sent(ctx: &Ctx, person: &Principal, id: &str, body: &Value) -> ApiResult<()> {
    let text = body["text"].as_str().map(str::trim).filter(|text| !text.is_empty());
    let text =
        text.ok_or_else(|| ApiError::bad(said("Write the message.", "Escribe el mensaje.", "Escreva a mensagem.")))?;
    let to = body["to"].as_str().filter(|to| !to.is_empty()).ok_or_else(missing)?;
    let post = ctx.backend.orchestrator.post().ok_or_else(missing)?;
    let circle = ctx.backend.store.circle_of(person.owner())?;
    let outgoing = Outgoing { to, text, reply_to: body["replyTo"].as_str() };
    post.send_as(&ItemId::from(id), &outgoing, person.owner(), &circle).map_err(|error| {
        tracing::warn!(item = id, to, %error, "a person's message to another task was not sent");
        ApiError::busy(said(
            "The message was not sent: the other task ended, the channel is closed or you cannot see it.",
            "El mensaje no se envió: la otra tarea terminó, el canal está cerrado o no puedes verla.",
            "A mensagem não foi enviada: a outra tarefa terminou, o canal está fechado ou você não pode vê-la.",
        ))
    })?;
    Ok(())
}

pub async fn send(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    blocking(move || sent(&ctx, &person, &id, &body)).await?;
    Ok(done())
}

fn blocked(ctx: &Ctx, person: &Principal, (id, other): (&str, &str), on: bool) -> ApiResult<()> {
    let store = &ctx.backend.store;
    let exchanged = || -> ApiResult<bool> { Ok(store.wrote_to(id, other)? || store.wrote_to(other, id)?) };
    if on && !exchanged()? {
        return Err(missing());
    }
    if !on && crate::scope::shared_mode() && store.blocked_by(id, other)?.is_some_and(|who| who != person.owner()) {
        let owner = crate::scope::item_owner(ctx, other)?.unwrap_or_default();
        if !crate::scope::may_see(ctx, person, &owner)? {
            return Err(crate::scope::not_allowed());
        }
    }
    if on { store.block_messages(id, other, person.owner())? } else { store.unblock_messages(id, other)? }
    let outcome = if on { "blocked" } else { "unblocked" };
    tracing::info!(target: "audit", user = person.owner(), from = id, to = other, outcome, "message.channel");
    Ok(())
}

pub async fn block(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((id, other)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let on = body["blocked"].as_bool().unwrap_or(true);
    blocking(move || blocked(&ctx, &person, (&id, &other), on)).await?;
    Ok(done())
}
