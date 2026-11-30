use std::collections::VecDeque;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use axum::Json;
use axum::Router;
use axum::extract::{Path as Route, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use domain::workflow::{ItemId, WorkItem};
use domain::{AskId, Decision, EngineEvent, RunId};
use futures_util::stream::{self, Stream, StreamExt};
use orchestrator::{Answer, Orchestrator, OrchestratorEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::state::Ctx;
use app::Hold;

pub const PREFIX: &str = "/api/cli/";
pub const TOKEN_FILE: &str = "cli.token";
const KEPT_EVENTS: usize = 4096;
const HELD_CHECK: std::time::Duration = std::time::Duration::from_secs(1);
const KEPT_STARTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "told", rename_all = "snake_case")]
pub enum Told {
    Engine { run: RunId, event: EngineEvent },
    Kernel { event: OrchestratorEvent },
    Item { item: Box<WorkItem> },
}

fn traced() -> &'static broadcast::Sender<(RunId, EngineEvent)> {
    static SENDER: OnceLock<broadcast::Sender<(RunId, EngineEvent)>> = OnceLock::new();
    SENDER.get_or_init(|| broadcast::channel(KEPT_EVENTS).0)
}

type Heard = broadcast::Receiver<(RunId, EngineEvent)>;

fn kept() -> std::sync::MutexGuard<'static, VecDeque<(ItemId, Heard)>> {
    static KEPT: Mutex<VecDeque<(ItemId, Heard)>> = Mutex::new(VecDeque::new());
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep(id: &ItemId, heard: Heard) {
    let mut kept = kept();
    if kept.len() >= KEPT_STARTS {
        kept.pop_front();
    }
    kept.push_back((id.clone(), heard));
}

fn heard_by(id: &ItemId) -> Heard {
    let mut kept = kept();
    let at = kept.iter().position(|(known, _)| known == id);
    at.and_then(|at| kept.remove(at)).map_or_else(|| traced().subscribe(), |(_, heard)| heard)
}

pub fn watcher() -> app::Watcher {
    std::sync::Arc::new(|run, event: &EngineEvent| {
        let _ = traced().send((run, event.clone()));
    })
}

pub fn token_file(data: &Path) -> PathBuf {
    data.join(TOKEN_FILE)
}

pub fn token(data: &Path) -> std::io::Result<String> {
    crate::mcp::kept_token(&token_file(data))
}

fn refused(data: &Path) -> Response {
    let told = format!("Send Authorization: Bearer <token>; the token is in {}.", token_file(data).display());
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": told }))).into_response()
}

fn allowed(ctx: &Ctx, headers: &HeaderMap) -> bool {
    let token = token(&ctx.backend.data).unwrap_or_default();
    crate::auth::settings::mode() != crate::auth::settings::Mode::Shared && crate::mcp::authorized(headers, &token)
}

fn failed(status: StatusCode, error: impl std::fmt::Display) -> Response {
    (status, Json(json!({ "error": error.to_string() }))).into_response()
}

pub fn routes() -> Router<Ctx> {
    Router::new()
        .route("/api/cli/runs", post(start))
        .route("/api/cli/runs/{id}/events", get(events))
        .route("/api/cli/runs/{id}/cancel", post(cancel))
        .route("/api/cli/runs/{id}/steps/{step}", post(human))
        .route("/api/cli/asks/{ask}", post(answer))
        .route("/api/cli/reload", post(reload))
        .route("/api/cli/processes/{provider}/{call}", post(process))
        .route("/api/cli/held/{port}", get(hold))
}

#[derive(Debug, Deserialize)]
struct Started {
    workflow: String,
    #[serde(default)]
    item: Value,
    #[serde(default)]
    model: Option<String>,
}

async fn start(State(ctx): State<Ctx>, headers: HeaderMap, Json(asked): Json<Started>) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    let mut item = if asked.item.is_object() { asked.item } else { json!({}) };
    if let Some(wanted) = asked.model {
        let client = ctx.backend.client.clone();
        let models = match tokio::task::spawn_blocking(move || client.models()).await {
            Ok(Ok(models)) => models,
            Ok(Err(error)) => return failed(StatusCode::BAD_GATEWAY, error),
            Err(error) => return failed(StatusCode::INTERNAL_SERVER_ERROR, error),
        };
        match crate::headless::model_id(&models, &wanted) {
            Ok(id) => item["model"] = Value::String(id),
            Err(error) => return failed(StatusCode::BAD_REQUEST, error),
        }
    }
    let heard = traced().subscribe();
    match ctx.backend.orchestrator.create_item(&asked.workflow, item) {
        Ok(id) => {
            keep(&id, heard);
            Json(json!({ "item": id })).into_response()
        }
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

fn snapshot(kernel: &Orchestrator, id: &ItemId) -> Option<Told> {
    kernel.item(id).ok().flatten().map(|item| Told::Item { item: Box::new(item) })
}

fn caught_up(kernel: &Orchestrator, id: &ItemId) -> (Vec<Told>, bool) {
    let mut told: Vec<Told> = snapshot(kernel, id).into_iter().collect();
    let ended = matches!(told.first(), Some(Told::Item { item }) if item.is_ended());
    let kernel_event = |event| Told::Kernel { event };
    for found in kernel.item_sessions(id).unwrap_or_default() {
        let event = OrchestratorEvent::Session { item: id.clone(), step: found.step, session: found.session };
        told.push(kernel_event(event));
    }
    for found in kernel.asks().into_iter().filter(|found| &found.item == id) {
        let (item, step, session, ask) = (found.item, found.step, found.session, found.ask);
        told.push(kernel_event(OrchestratorEvent::Asked { item, step, session, ask }));
    }
    if ended {
        told.push(kernel_event(OrchestratorEvent::ItemEnded { item: id.clone() }));
    }
    (told, ended)
}

pub fn followed(kernel: Orchestrator, id: ItemId) -> impl Stream<Item = Told> {
    let receiver = kernel.subscribe();
    let (told, ended) = caught_up(&kernel, &id);
    let following = stream::unfold((receiver, kernel, id, ended), |(mut receiver, kernel, id, ended)| async move {
        if ended {
            return None;
        }
        loop {
            let event = match receiver.recv().await {
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let (told, ended) = caught_up(&kernel, &id);
                    return Some((stream::iter(told), (receiver, kernel, id, ended)));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            if !concerns(&event, &id) {
                continue;
            }
            let ends = matches!(event, OrchestratorEvent::ItemEnded { .. });
            let mut told: Vec<Told> = snapshot(&kernel, &id).into_iter().collect();
            told.push(Told::Kernel { event });
            return Some((stream::iter(told), (receiver, kernel, id, ends)));
        }
    });
    stream::iter(told).chain(following.flatten())
}

fn concerns(event: &OrchestratorEvent, id: &ItemId) -> bool {
    match event {
        OrchestratorEvent::ItemChanged { item, .. }
        | OrchestratorEvent::ItemEnded { item }
        | OrchestratorEvent::Session { item, .. }
        | OrchestratorEvent::Asked { item, .. }
        | OrchestratorEvent::AskClosed { item, .. } => item == id,
    }
}

fn engine_told(receiver: Heard) -> impl Stream<Item = Told> {
    stream::unfold(receiver, |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok((run, event)) => return Some((Told::Engine { run, event }, receiver)),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
}

async fn events(State(ctx): State<Ctx>, headers: HeaderMap, Route(id): Route<String>) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    let id = ItemId::from(id.as_str());
    let kernel = ctx.backend.orchestrator.clone();
    if kernel.item(&id).ok().flatten().is_none() {
        return failed(StatusCode::NOT_FOUND, format!("there is no item {id}"));
    }
    let heard = heard_by(&id);
    let ending = followed(kernel, id).map(Some).chain(stream::iter([None]));
    let joined = stream::select(ending, engine_told(heard).map(Some)).take_while(|told| std::future::ready(told.is_some()));
    let sent = joined.filter_map(|told| async move {
        let told = told?;
        serde_json::to_string(&told).ok().map(|data| Ok::<Event, Infallible>(Event::default().data(data)))
    });
    Sse::new(sent).keep_alive(KeepAlive::default()).into_response()
}

async fn cancel(State(ctx): State<Ctx>, headers: HeaderMap, Route(id): Route<String>) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    match ctx.backend.orchestrator.cancel(&ItemId::from(id.as_str())) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

#[derive(Debug, Deserialize)]
struct Acted {
    action: String,
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    asked: Option<String>,
}

async fn human(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Route((id, step)): Route<(String, String)>,
    Json(acted): Json<Acted>,
) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    let payload = if acted.payload.is_null() { json!({}) } else { acted.payload };
    let (action, asked) = (acted.action.as_str(), acted.asked.as_deref());
    let answer = Answer { step: &step, asked, action, payload: &payload, by: brand::COMMAND };
    match ctx.backend.orchestrator.answer(&ItemId::from(id.as_str()), &answer) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

async fn answer(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Route(ask): Route<String>,
    Json(decision): Json<Decision>,
) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    match ctx.backend.orchestrator.answer_ask(&AskId(ask), &decision) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

async fn process(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Route((provider, call)): Route<(String, String)>,
    Json(arguments): Json<Value>,
) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    match tokio::task::spawn_blocking(move || app::lent_process(&provider, &call, &arguments)).await {
        Ok(Ok(answer)) => Json(json!({ "answer": answer })).into_response(),
        Ok(Err(error)) => failed(StatusCode::BAD_REQUEST, error),
        Err(error) => failed(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn hold(State(ctx): State<Ctx>, headers: HeaderMap, Route(port): Route<u16>) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    let Some(held) = app::held_process(port) else {
        return failed(StatusCode::NOT_FOUND, format!("no process of a provider listens on port {port}"));
    };
    let waiting = stream::unfold(held, |held| async move {
        let _held = held;
        std::future::pending::<Option<(Result<Event, Infallible>, Hold)>>().await
    });
    let every = KeepAlive::new().interval(HELD_CHECK);
    Sse::new(waiting).keep_alive(every).into_response()
}

async fn reload(State(ctx): State<Ctx>, headers: HeaderMap) -> Response {
    if !allowed(&ctx, &headers) {
        return refused(&ctx.backend.data);
    }
    let backend = ctx.backend.clone();
    match tokio::task::spawn_blocking(move || crate::reload::reload(&backend)).await {
        Ok(reloaded) => Json(reloaded).into_response(),
        Err(error) => failed(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}
