use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::Principal;
use orchestrator::repository_discovery::{Found, asked, understood};
use serde_json::Value;

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, Shared};

fn missing() -> ApiError {
    ApiError::missing(said("That folder does not exist.", "Esa carpeta no existe.", "Essa pasta não existe."))
}

fn within(folder: &Path, root: Option<&Path>) -> ApiResult<PathBuf> {
    let real = std::fs::canonicalize(folder).ok().filter(|real| folder.is_absolute() && real.is_dir());
    let real = real.ok_or_else(missing)?;
    let Some(root) = root else { return Ok(real) };
    let allowed = std::fs::canonicalize(root).is_ok_and(|root| real != root && real.starts_with(root));
    if allowed { Ok(real) } else { Err(missing()) }
}

fn discovered(shared: &Shared, folder: &Path) -> ApiResult<Found> {
    let asked = asked(folder);
    let Some(prompt) = asked.prompt else { return Ok(Found { variables: asked.variables, ..Found::default() }) };
    let models = shared.backend.client.models().map_err(ApiError::failed)?;
    let model = domain::model::choose_model(&models, None).ok_or_else(|| ApiError::bad(crate::models::none()))?;
    let session = shared.backend.client.session(folder.to_path_buf(), model);
    let answer = session.answer(&prompt, Vec::new()).and_then(app::Run::answer_text).map_err(ApiError::failed)?;
    understood(&answer, asked.variables).ok_or_else(|| {
        ApiError::bad(said(
            "The model's answer could not be read. Try again.",
            "No se pudo leer la respuesta del modelo. Inténtalo de nuevo.",
            "Não deu para ler a resposta do modelo. Tente de novo.",
        ))
    })
}

pub async fn discover(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let root = crate::scope::shared_mode().then(|| crate::workspaces::root(&ctx, person.owner()));
    let folder = within(Path::new(body["directory"].as_str().unwrap_or_default().trim()), root.as_deref())?;
    let shared = Arc::clone(&ctx);
    let found = crate::sessions::blocking(move || discovered(&shared, &folder)).await?;
    Ok(reply(found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_server_only_reads_the_folders_of_the_person() {
        let data = tempfile::tempdir().expect("data");
        let (mine, theirs) = (data.path().join("ana"), data.path().join("bia"));
        for folder in [&mine, &theirs] {
            std::fs::create_dir_all(folder.join("r1")).expect("folder");
        }
        assert!(within(&mine.join("r1"), Some(&mine)).is_ok());
        assert!(within(&theirs.join("r1"), Some(&mine)).is_err());
        assert!(within(&mine.join("../bia/r1"), Some(&mine)).is_err());
        assert!(within(&mine, Some(&mine)).is_err());
        assert!(within(&theirs.join("r1"), None).is_ok());
        assert!(within(Path::new("relative"), None).is_err());
        assert!(within(Path::new(""), None).is_err());
    }
}
