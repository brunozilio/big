mod computer;
mod conversations;
mod line;
mod place;
mod request;

use std::convert::Infallible;
use std::sync::Arc;

use app::{ClientCommand, Envelope, Reply};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use domain::principal::Principal;
use futures_util::stream::{self, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::scope;
use crate::state::{Ctx, Shared};
use line::{Line, Seen};
pub use conversations::computer_of;
pub use line::Lines;
pub use place::application;

pub const NAME: &str = "terminal";
const KEEP_ALIVE: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Default, Deserialize)]
pub struct Opened {
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    application: Option<String>,
    #[serde(default)]
    computer: Option<computer::Lent>,
}

#[derive(Debug, Deserialize)]
pub struct Following {
    #[serde(default)]
    after: u64,
}

pub fn routes() -> Router<Ctx> {
    Router::new()
        .route("/api/terminal", post(open))
        .route("/api/terminal/{id}", delete(close))
        .route("/api/terminal/{id}/events", get(events))
        .route("/api/terminal/{id}/commands", post(command))
        .route("/api/terminal/{id}/calls/{call}", post(answer))
}

pub fn admitted(ctx: &Ctx, headers: &HeaderMap) -> ApiResult<()> {
    if scope::shared_mode() || crate::cli::allowed(ctx, headers) {
        return Ok(());
    }
    Err(crate::auth::signed_out_error())
}

fn gone() -> ApiError {
    ApiError::missing(said(
        "This terminal is no longer connected.",
        "Esta terminal ya no está conectada.",
        "Este terminal não está mais conectado.",
    ))
}

fn crowded() -> ApiError {
    ApiError::busy(said(
        "Too many terminals are connected.",
        "Hay demasiadas terminales conectadas.",
        "Há terminais demais conectados.",
    ))
}

fn line_of(ctx: &Ctx, person: &Principal, headers: &HeaderMap, id: &str) -> ApiResult<Arc<Line>> {
    admitted(ctx, headers)?;
    ctx.lines.of(person.owner(), id).ok_or_else(gone)
}

fn named(opened: &Opened) -> Option<&str> {
    opened.application.as_deref().map(str::trim).filter(|wanted| !wanted.is_empty())
}

fn lent(opened: &Opened) -> ApiResult<Option<computer::Lent>> {
    let lent = opened.computer.clone().map(computer::Lent::checked).transpose()?;
    if lent.is_some() && !scope::shared_mode() {
        return Err(ApiError::bad(said(
            "This app already works on this computer.",
            "Esta app ya trabaja en esta computadora.",
            "Este app já trabalha neste computador.",
        )));
    }
    Ok(lent)
}

fn places(
    shared: &Shared,
    person: &Principal,
    id: &str,
    opened: &Opened,
    lent: Option<&computer::Lent>,
) -> ApiResult<place::Places> {
    if let Some(lent) = lent {
        return place::scratch(shared, person, &lent.label());
    }
    match (scope::shared_mode(), opened.folder.as_deref()) {
        (false, Some(folder)) => place::folder(folder),
        (false, None) => Err(ApiError::bad(said("Say the folder.", "Indica la carpeta.", "Diga a pasta."))),
        (true, _) => {
            place::workspace(shared, person, id, named(opened))
        }
    }
}

fn seen(ctx: &Ctx) -> Seen {
    let (weak, runtime) = (Arc::downgrade(ctx), tokio::runtime::Handle::current());
    Box::new(move |line, session, event| {
        let Some(shared) = weak.upgrade() else { return };
        if matches!(event, app::EngineEvent::SessionStarted(_)) {
            let (shared, line, session) = (Arc::clone(&shared), Arc::clone(line), session.to_owned());
            runtime.spawn_blocking(move || conversations::begun(&shared, &line, &session));
        }
        crate::sessions::watched(&shared, session, event);
    })
}

fn opened(ctx: &Ctx, person: &Principal, wanted: &Opened) -> ApiResult<Value> {
    if ctx.lines.held_by(person.owner()) >= brand::server::TERMINALS_PER_PERSON.count(1..=10_000, 32) {
        return Err(crowded());
    }
    let id = crate::attachments::random_id()?;
    let lent = lent(wanted)?;
    let places = places(ctx, person, &id, wanted, lent.as_ref())?;
    let (wake, woken) = crossbeam_channel::bounded(1);
    let backend = ctx.backend.client.backend(Arc::new(move || {
        let _ = wake.try_send(());
    }));
    let backend = backend.map_err(ApiError::failed)?;
    let folder = places.0.clone();
    let chosen = match (scope::shared_mode(), named(wanted)) {
        (true, Some(name)) => Some(place::application(ctx, person, name)?.id),
        _ => None,
    };
    let (weak, ended) = (Arc::downgrade(ctx), id.clone());
    let forget = move || {
        if let Some(shared) = weak.upgrade() {
            shared.lines.forget(&ended);
            if let Some(together) = shared.backend.peers.together() {
                together.line_closed(&ended);
            }
        }
    };
    let asker = (person.owner().to_owned(), chosen, lent);
    let line = Line::open(asker, places, (backend, woken), seen(ctx), forget);
    ctx.lines.add(&id, line.map_err(ApiError::failed)?);
    if let Some(together) = ctx.backend.peers.together() {
        together.line_opened(&id)?;
    }
    tracing::info!(target: "audit", user = %person.user, line = %id, "terminal.opened");
    let agents: Vec<Value> = crate::content_agents::listed(&folder)
        .into_iter()
        .map(|(name, about)| json!({ "name": name, "about": about }))
        .collect();
    Ok(json!({ "id": id, "folder": folder.to_string_lossy(), "agents": agents }))
}

async fn open(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Json(wanted): Json<Opened>,
) -> ApiResult<Response> {
    admitted(&ctx, &headers)?;
    Ok(reply(crate::sessions::blocking(move || opened(&ctx, &person, &wanted)).await?))
}

async fn close(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    line_of(&ctx, &person, &headers, &id)?.close();
    Ok(done())
}

async fn command(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(sent): Json<Envelope<ClientCommand>>,
) -> ApiResult<Response> {
    let line = line_of(&ctx, &person, &headers, &id)?;
    crate::sessions::blocking(move || {
        if matches!(sent.payload, ClientCommand::ListSessions) {
            let found = conversations::of(&ctx, &person, &line)?;
            line.answer(sent.id, Reply::Sessions(found));
            return Ok(());
        }
        if let ClientCommand::SubmitPrompt { run, request } = &sent.payload {
            line.asked(*run, &request.prompt.text);
        }
        let payload = request::admitted(&ctx, &person, &line, sent.payload)?;
        if line.send(Envelope { id: sent.id, payload }) { Ok(()) } else { Err(gone()) }
    })
    .await?;
    Ok(StatusCode::ACCEPTED.into_response())
}

async fn answer(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Path((id, call)): Path<(String, u64)>,
    Json(answer): Json<Value>,
) -> ApiResult<Response> {
    line_of(&ctx, &person, &headers, &id)?.answered(call, answer);
    Ok(done())
}

async fn events(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(following): Query<Following>,
) -> ApiResult<Response> {
    let line = line_of(&ctx, &person, &headers, &id)?;
    let told = stream::unfold(line.follow(following.after), |mut stream| async move {
        let events = stream.next().await?;
        Some((stream::iter(events), stream))
    });
    let sent = told.flatten().map(|(at, data)| Ok::<Event, Infallible>(Event::default().id(at.to_string()).data(data)));
    let response = Sse::new(sent).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)).into_response();
    Ok(crate::auth::session::lasting(&ctx, &headers, response))
}
