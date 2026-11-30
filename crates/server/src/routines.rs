use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Extension, Json};
use domain::principal::Principal;
use domain::routine::Routine;
use orchestrator::routines::{Checked, Draft, Refused, Understood, interprets, understood};
use serde::Deserialize;
use serde_json::json;

use crate::error::{ApiError, ApiResult, Spoken, json as reply, said};
use crate::state::Ctx;

fn unknown() -> Spoken {
    said("There is no such routine.", "No existe esa rutina.", "Não há essa rotina.")
}

fn refused(refused: Refused) -> ApiError {
    match refused {
        Refused::Person(_) => ApiError::new(
            StatusCode::FORBIDDEN,
            "not_yours",
            said(
                "A routine runs only for the person who creates it.",
                "Una rutina se ejecuta solo para quien la crea.",
                "A rotina roda só para quem a cria.",
            ),
        ),
        Refused::Workflow(name) => ApiError::bad(said(
            format!("There is no workflow named {name}."),
            format!("No hay un workflow llamado {name}."),
            format!("Não há workflow chamado {name}."),
        )),
        Refused::Cron(error) => ApiError::bad(said(
            format!("The schedule is not a valid cron: {error}."),
            format!("La agenda no es un cron válido: {error}."),
            format!("O agendamento não é um cron válido: {error}."),
        )),
        Refused::Zone(zone) => ApiError::bad(said(
            format!("{zone} is not a time zone."),
            format!("{zone} no es una zona horaria."),
            format!("{zone} não é um fuso horário."),
        )),
        Refused::Window => ApiError::bad(said(
            "The routine ends before it starts.",
            "La rutina termina antes de empezar.",
            "A rotina termina antes de começar.",
        )),
        Refused::Application(id) => ApiError::bad(said(
            format!("There is no application {id}."),
            format!("No existe la aplicación {id}."),
            format!("Não há a aplicação {id}."),
        )),
        Refused::Missing => ApiError::missing(unknown()),
        Refused::Stale(current) => ApiError::new(
            StatusCode::CONFLICT,
            "stale",
            said(
                format!("The routine changed meanwhile; it is at version {current}."),
                format!("La rutina cambió mientras tanto; está en la versión {current}."),
                format!("A rotina mudou nesse meio-tempo; está na versão {current}."),
            ),
        ),
        Refused::Closed(_) => ApiError::new(
            StatusCode::CONFLICT,
            "closed",
            said(
                "A canceled routine is not edited.",
                "Una rutina cancelada no se edita.",
                "Rotina cancelada não se edita.",
            ),
        ),
    }
}

fn answered(checked: Checked<Routine>) -> ApiResult<Response> {
    checked.map(|routine| reply(&routine)).map_err(refused)
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let routines = ctx.backend.orchestrator.routines_of(Some(person.owner()))?;
    Ok(reply(json!({ "routines": routines })))
}

pub async fn create(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(draft): Json<Draft>,
) -> ApiResult<Response> {
    answered(ctx.backend.orchestrator.create_routine(person.owner(), draft)?)
}

#[derive(Debug, Deserialize)]
pub struct Revised {
    version: u32,
    #[serde(flatten)]
    draft: Draft,
}

pub async fn update(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    Json(revised): Json<Revised>,
) -> ApiResult<Response> {
    answered(ctx.backend.orchestrator.revise_routine(&id, revised.version, revised.draft)?)
}

pub async fn cancel(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    let canceled = ctx.backend.orchestrator.cancel_routine(&id)?.ok_or_else(|| ApiError::missing(unknown()))?;
    Ok(reply(&canceled))
}

pub async fn versions(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    let versions = ctx.backend.orchestrator.routine_versions(&id)?;
    if versions.is_empty() {
        return Err(ApiError::missing(unknown()));
    }
    Ok(reply(json!({ "versions": versions })))
}

#[derive(Debug, Deserialize)]
pub struct Phrase {
    text: String,
}

pub async fn interpret(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(phrase): Json<Phrase>,
) -> ApiResult<Response> {
    let language = ctx.backend.store.language_for(person.owner())?;
    let read = tokio::task::spawn_blocking(move || understood(&phrase.text, language));
    match read.await.map_err(ApiError::failed)? {
        Understood::Read(found) => Ok(reply(json!({ "interpreted": found, "confirm": true }))),
        Understood::Unclear => Err(ApiError::bad(said(
            "That was not understood; write the cron instead.",
            "No se entendió; escribe el cron.",
            "Não entendi; escreva o cron.",
        ))),
        Understood::Missing => Err(ApiError::missing(said(
            "Nothing here reads a phrase; write the cron instead.",
            "Nada aquí lee una frase; escribe el cron.",
            "Nada aqui lê uma frase; escreva o cron.",
        ))),
    }
}

pub async fn starters(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let language = ctx.backend.store.language_for(person.owner())?;
    let orchestrator = ctx.backend.orchestrator.clone();
    let found = tokio::task::spawn_blocking(move || orchestrator.routine_starters(language));
    let found = found.await.map_err(ApiError::failed)?;
    Ok(reply(json!({ "starters": found, "interprets": interprets() })))
}

pub fn routes() -> Router<Ctx> {
    Router::new()
        .route("/api/routines", get(list).post(create))
        .route("/api/routines/interpret", post(interpret))
        .route("/api/routines/starters", get(starters))
        .route("/api/routines/{id}", put(update).delete(cancel))
        .route("/api/routines/{id}/versions", get(versions))
}
