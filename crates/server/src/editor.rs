use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as Route, State};
use axum::response::Response;
use domain::workflow::ItemId;
use platform::opening::Opening;
use serde_json::Value;

use crate::error::{ApiError, ApiResult, done, said};
use crate::sessions::{blocking, folder, valid};
use crate::state::{Ctx, Shared};

fn no_folder() -> ApiError {
    ApiError::missing(said(
        "This item has no folder to open yet.",
        "Este ítem todavía no tiene una carpeta para abrir.",
        "Esta tarefa ainda não tem uma pasta para abrir.",
    ))
}

pub fn located(folder: &Path, wanted: &str) -> Option<PathBuf> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    let path = Path::new(wanted);
    let full = if path.is_absolute() { path.to_path_buf() } else { folder.join(path) };
    full.canonicalize().ok().filter(|found| found.is_file())
}

fn opener() -> ApiResult<orchestrator::openers::Opener> {
    orchestrator::openers::chosen().ok_or_else(|| {
        ApiError::missing(said(
            "Nothing is set up to open files here.",
            "No hay nada configurado para abrir archivos aquí.",
            "Nada está configurado para abrir arquivos aqui.",
        ))
    })
}

pub fn editor_name() -> String {
    orchestrator::openers::chosen().map(|opener| opener.name).unwrap_or_default()
}

fn launch(opening: &Opening, within: Option<&Path>) -> ApiResult<()> {
    platform::opening::launch(opening, within).map_err(ApiError::failed)
}

fn open_now(shared: &Shared, session: &str, body: &Value) -> ApiResult<()> {
    let folder = folder(shared, session)?;
    let wanted = body["path"].as_str().unwrap_or_default();
    let file = located(&folder, wanted).ok_or_else(|| {
        ApiError::missing(said(
            "That file is not in this session's folder.",
            "Ese archivo no está en la carpeta de esta sesión.",
            "Esse arquivo não está na pasta desta sessão.",
        ))
    })?;
    let line = body["line"].as_u64().unwrap_or(1);
    let column = body["column"].as_u64().unwrap_or(1);
    let opening = opener()?.file(&file, line, column).map_err(ApiError::failed)?;
    launch(&opening, None)
}

fn open_item(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    let found =
        shared.backend.orchestrator.folders(id)?.ok_or_else(|| {
            ApiError::missing(said("There is no such item.", "No existe ese ítem.", "Não há esse item."))
        })?;
    if found.folders.is_empty() {
        return Err(no_folder());
    }
    let opening = opener()?.folders(&found.folders, &found.workspace).map_err(ApiError::failed)?;
    launch(&opening, found.workspace.parent())
}

pub async fn open_folders(State(ctx): State<Ctx>, Route(id): Route<String>) -> ApiResult<Response> {
    let id = ItemId::from(id.as_str());
    let shared = Arc::clone(&ctx);
    blocking(move || open_item(&shared, &id)).await?;
    Ok(done())
}

pub async fn open(State(ctx): State<Ctx>, Route(id): Route<String>, Json(body): Json<Value>) -> ApiResult<Response> {
    let id = valid(&id)?.to_owned();
    let shared = Arc::clone(&ctx);
    blocking(move || open_now(&shared, &id, &body)).await?;
    Ok(done())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_is_found_inside_the_session_folder() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir(dir.path().join("test")).expect("mkdir");
        std::fs::write(dir.path().join("test/calc.test.js"), "").expect("write");
        let found = located(dir.path(), "test/calc.test.js").expect("found");
        assert!(found.ends_with("test/calc.test.js"));
        assert!(located(dir.path(), "test/missing.js").is_none());
        assert!(located(dir.path(), "test").is_none());
        assert!(located(dir.path(), " ").is_none());
    }
}
