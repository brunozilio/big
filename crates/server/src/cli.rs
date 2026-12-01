use std::collections::{HashMap, HashSet, VecDeque};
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
use domain::principal::Principal;
use domain::workflow::{ItemId, WorkItem};
use domain::{AskId, Decision, EngineEvent, RunId};
use futures_util::stream::{self, Stream, StreamExt};
use orchestrator::{Answer, Orchestrator, OrchestratorEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::scope;
use crate::state::Ctx;

pub const PREFIX: &str = "/api/cli/";
pub const TOKEN_FILE: &str = "cli.token";
const KEPT_EVENTS: usize = 4096;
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

pub fn followed_by_someone() -> bool {
    traced().receiver_count() > kept().len()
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

type Spoken = (String, EngineEvent);

#[derive(Debug)]
pub struct Runs {
    told: broadcast::Sender<Spoken>,
    kept: Mutex<VecDeque<(ItemId, broadcast::Receiver<Spoken>)>>,
}

impl Default for Runs {
    fn default() -> Self {
        Runs { told: broadcast::channel(KEPT_EVENTS).0, kept: Mutex::default() }
    }
}

impl Runs {
    pub fn session_told(&self, session: &str, event: &EngineEvent) {
        if self.told.receiver_count() > 0 {
            let _ = self.told.send((session.to_owned(), event.clone()));
        }
    }

    fn keep(&self, id: &ItemId, heard: broadcast::Receiver<Spoken>) {
        let mut kept = crate::state::held(&self.kept);
        if kept.len() >= KEPT_STARTS {
            kept.pop_front();
        }
        kept.push_back((id.clone(), heard));
    }

    fn heard_by(&self, id: &ItemId) -> broadcast::Receiver<Spoken> {
        let mut kept = crate::state::held(&self.kept);
        let at = kept.iter().position(|(known, _)| known == id);
        at.and_then(|at| kept.remove(at)).map_or_else(|| self.told.subscribe(), |(_, heard)| heard)
    }
}

pub fn spoken_here(ctx: &Ctx, id: &ItemId) -> impl Stream<Item = Told> + use<> {
    sessions_of(ctx.backend.orchestrator.clone(), id, ctx.runs.heard_by(id))
}

fn sessions_of(kernel: Orchestrator, id: &ItemId, heard: broadcast::Receiver<Spoken>) -> impl Stream<Item = Told> + use<> {
    let (id, runs) = (id.clone(), HashMap::<String, RunId>::new());
    let told = stream::unfold((heard, kernel, id, runs), |(mut heard, kernel, id, mut runs)| async move {
        loop {
            let (session, event) = match heard.recv().await {
                Ok(spoken) => spoken,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            if let Some(run) = runs.get(&session).copied() {
                return Some((vec![Told::Engine { run, event }], (heard, kernel, id, runs)));
            }
            let known = kernel.item_sessions(&id).unwrap_or_default();
            if !known.iter().any(|known| known.session == session) {
                continue;
            }
            let run = RunId::new();
            runs.insert(session.clone(), run);
            let opening = EngineEvent::SessionStarted(domain::SessionId(session));
            let mut told = vec![Told::Engine { run, event: opening.clone() }];
            if event != opening {
                told.push(Told::Engine { run, event });
            }
            return Some((told, (heard, kernel, id, runs)));
        }
    });
    told.flat_map(stream::iter)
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

pub fn allowed(ctx: &Ctx, headers: &HeaderMap) -> bool {
    if ctx.backend.peers.verified(headers) {
        return true;
    }
    let token = token(&ctx.backend.data).unwrap_or_default();
    crate::auth::settings::mode() != crate::auth::settings::Mode::Shared && crate::mcp::authorized(headers, &token)
}

fn caller(ctx: &Ctx, headers: &HeaderMap) -> Result<Principal, Box<Response>> {
    if !scope::shared_mode() {
        return match crate::auth::session::person(ctx, headers) {
            Ok(Some(person)) if allowed(ctx, headers) => Ok(person),
            _ => Err(Box::new(refused(&ctx.backend.data))),
        };
    }
    let person = match crate::auth::session::bearer_in(headers) {
        Some(_) => crate::auth::session::person(ctx, headers),
        None => Ok(None),
    };
    let person = person.and_then(|person| person.ok_or_else(crate::auth::signed_out_error));
    let person = person.and_then(|person| {
        let grants = crate::roles::standing(ctx, &person).grants;
        if grants.has(crate::roles::Grant::Use) { Ok(person) } else { Err(scope::not_allowed()) }
    });
    person.map_err(|error| Box::new(error.into_response()))
}

fn item_caller(ctx: &Ctx, headers: &HeaderMap, id: &ItemId) -> Result<Principal, Box<Response>> {
    let person = caller(ctx, headers)?;
    if !scope::shared_mode() {
        return Ok(person);
    }
    let owner = scope::item_owner(ctx, id.as_str());
    let seen = owner.and_then(|owner| owner.map_or(Ok(false), |owner| scope::may_see(ctx, &person, &owner)));
    match seen {
        Ok(true) => Ok(person),
        Ok(false) => Err(Box::new(failed(StatusCode::NOT_FOUND, format!("there is no item {id}")))),
        Err(error) => Err(Box::new(error.into_response())),
    }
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
    let person = match caller(&ctx, &headers) {
        Ok(person) => person,
        Err(refused) => return *refused,
    };
    if scope::shared_mode() {
        return shared_start(ctx, person, asked).await;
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
    let (heard, spoken) = (traced().subscribe(), ctx.runs.told.subscribe());
    match ctx.backend.orchestrator.create_item(&asked.workflow, item) {
        Ok(id) => {
            match ctx.backend.peers.together() {
                Some(_) => ctx.runs.keep(&id, spoken),
                None => keep(&id, heard),
            }
            Json(json!({ "item": id })).into_response()
        }
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

async fn shared_start(ctx: Ctx, person: Principal, asked: Started) -> Response {
    let mut body = if asked.item.is_object() { asked.item } else { json!({}) };
    body["workflow"] = Value::String(asked.workflow);
    if body["text"].as_str().is_none_or(str::is_empty) {
        let said = [&body["description"], &body["title"]].into_iter().find(|value| value.is_string());
        body["text"] = said.cloned().unwrap_or(Value::Null);
    }
    if let Some(named) = body["application"].as_str().map(str::to_owned) {
        match crate::terminal::application(&ctx, &person, &named) {
            Ok(found) => body["application"] = Value::String(found.id),
            Err(error) => return error.into_response(),
        }
    }
    if let Some(wanted) = asked.model {
        let known = crate::sessions::blocking({
            let ctx = ctx.clone();
            move || crate::models::known(&ctx)
        });
        let found = match known.await {
            Ok(models) => crate::headless::model_id(&models, &wanted),
            Err(error) => return error.into_response(),
        };
        match found {
            Ok(id) => body["model"] = Value::String(id),
            Err(error) => return failed(StatusCode::BAD_REQUEST, error),
        }
    }
    let heard = ctx.runs.told.subscribe();
    match crate::items::created(&ctx, &person, &body).await {
        Ok(id) => {
            ctx.runs.keep(&id, heard);
            Json(json!({ "item": id })).into_response()
        }
        Err(error) => error.into_response(),
    }
}

fn snapshot(kernel: &Orchestrator, id: &ItemId) -> Option<Told> {
    kernel.item(id).ok().flatten().map(|item| Told::Item { item: Box::new(item) })
}

fn caught_up(kernel: &Orchestrator, id: &ItemId) -> (Vec<Told>, bool) {
    let mut told: Vec<Told> = snapshot(kernel, id).into_iter().collect();
    let ended = matches!(told.first(), Some(Told::Item { item }) if item.is_ended());
    let kernel_event = |event| Told::Kernel { event };
    told.extend(sessions_begun(kernel, id));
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
    let mut known = HashSet::new();
    let told = fresh(&mut known, told);
    let state = (receiver, kernel, id, ended, known);
    let following = stream::unfold(state, |(mut receiver, kernel, id, ended, mut known)| async move {
        if ended {
            return None;
        }
        loop {
            let event = match receiver.recv().await {
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let (told, ended) = caught_up(&kernel, &id);
                    return Some((stream::iter(told), (receiver, kernel, id, ended, known)));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            if !concerns(&event, &id) {
                continue;
            }
            let ends = matches!(event, OrchestratorEvent::ItemEnded { .. });
            let mut told: Vec<Told> = snapshot(&kernel, &id).into_iter().collect();
            if matches!(event, OrchestratorEvent::ItemChanged { .. }) {
                told.extend(sessions_begun(&kernel, &id));
            }
            told.push(Told::Kernel { event });
            let told = fresh(&mut known, told);
            return Some((stream::iter(told), (receiver, kernel, id, ends, known)));
        }
    });
    stream::iter(told).chain(following.flatten())
}

fn sessions_begun(kernel: &Orchestrator, id: &ItemId) -> Vec<Told> {
    let begun = kernel.item_sessions(id).unwrap_or_default().into_iter();
    let event = |found: orchestrator::ItemSession| OrchestratorEvent::Session {
        item: id.clone(),
        step: found.step,
        session: found.session,
    };
    begun.map(|found| Told::Kernel { event: event(found) }).collect()
}

fn fresh(known: &mut HashSet<(String, String)>, told: Vec<Told>) -> Vec<Told> {
    let new = |told: &Told| match told {
        Told::Kernel { event: OrchestratorEvent::Session { step, session, .. } } => {
            known.insert((step.clone(), session.clone()))
        }
        _ => true,
    };
    told.into_iter().filter(new).collect()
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
    let id = ItemId::from(id.as_str());
    if let Err(refused) = item_caller(&ctx, &headers, &id) {
        return *refused;
    }
    let kernel = ctx.backend.orchestrator.clone();
    if kernel.item(&id).ok().flatten().is_none() {
        return failed(StatusCode::NOT_FOUND, format!("there is no item {id}"));
    }
    let together = ctx.backend.peers.together().is_some();
    let engine = match (together, scope::shared_mode()) {
        (true, _) => crate::runs_elsewhere::engine(&ctx, &id).boxed(),
        (false, true) => spoken_here(&ctx, &id).boxed(),
        (false, false) => engine_told(heard_by(&id)).boxed(),
    };
    let last = stream::once(async move {
        if together {
            tokio::time::sleep(crate::runs_elsewhere::LAST_WORDS).await;
        }
        None
    });
    let ending = followed(kernel, id).map(Some).chain(last);
    let joined = stream::select(ending, engine.map(Some)).take_while(|told| std::future::ready(told.is_some()));
    let sent = joined.filter_map(|told| async move {
        let told = told?;
        serde_json::to_string(&told).ok().map(|data| Ok::<Event, Infallible>(Event::default().data(data)))
    });
    let told = Sse::new(sent).keep_alive(KeepAlive::default()).into_response();
    ctx.drain.ending(crate::auth::session::lasting(&ctx, &headers, told))
}

async fn cancel(State(ctx): State<Ctx>, headers: HeaderMap, Route(id): Route<String>) -> Response {
    if let Err(refused) = item_caller(&ctx, &headers, &ItemId::from(id.as_str())) {
        return *refused;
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
    let person = match item_caller(&ctx, &headers, &ItemId::from(id.as_str())) {
        Ok(person) => person,
        Err(refused) => return *refused,
    };
    let by = if scope::shared_mode() { person.owner() } else { brand::COMMAND };
    let payload = if acted.payload.is_null() { json!({}) } else { acted.payload };
    let (action, asked) = (acted.action.as_str(), acted.asked.as_deref());
    let answer = Answer { step: &step, asked, action, payload: &payload, by };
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
    let asked = crate::inbox::pending_ask(&ctx, &ask);
    let item = asked.map_or_else(|| ItemId::from(""), |pending| pending.item);
    if let Err(refused) = item_caller(&ctx, &headers, &item) {
        return *refused;
    }
    match ctx.backend.orchestrator.answer_ask(&AskId(ask), &decision) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(StatusCode::BAD_REQUEST, error),
    }
}

