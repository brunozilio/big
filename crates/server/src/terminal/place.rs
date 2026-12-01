use std::path::{Path, PathBuf};

use domain::principal::Principal;
use store::Application;
use store::ownership::APPLICATION;

use crate::error::{ApiError, ApiResult, said};
use crate::scope;
use crate::state::Shared;

const SCRATCH_LETTERS: usize = 24;

pub type Places = (PathBuf, Vec<PathBuf>, Vec<PathBuf>);

fn no_folder() -> ApiError {
    ApiError::bad(said("There is no such folder.", "No existe esa carpeta.", "Não há essa pasta."))
}

fn unknown(name: &str) -> ApiError {
    ApiError::missing(said(
        format!("There is no application called {name}."),
        format!("No existe la aplicación {name}."),
        format!("Não há a aplicação {name}."),
    ))
}

fn ambiguous(name: &str) -> ApiError {
    ApiError::bad(said(
        format!("More than one application is called {name}; use its id."),
        format!("Hay más de una aplicación llamada {name}; usa su id."),
        format!("Mais de uma aplicação se chama {name}; use o id."),
    ))
}

pub fn folder(given: &str) -> ApiResult<Places> {
    let path = Path::new(given);
    if !path.is_absolute() {
        return Err(no_folder());
    }
    let found = std::fs::canonicalize(path).map_err(|_| no_folder())?;
    if found.is_dir() { Ok((found, Vec::new(), Vec::new())) } else { Err(no_folder()) }
}

fn visible(shared: &Shared, person: &Principal) -> ApiResult<Vec<Application>> {
    let mut found = Vec::new();
    for application in shared.backend.store.applications()? {
        let owner = shared.backend.store.owner_of(APPLICATION, &application.id)?;
        if !scope::shared_mode() || scope::may_see(shared, person, &owner)? {
            found.push(application);
        }
    }
    Ok(found)
}

pub fn application(shared: &Shared, person: &Principal, wanted: &str) -> ApiResult<Application> {
    let known = visible(shared, person)?;
    if let Some(found) = known.iter().find(|application| application.id == wanted) {
        return Ok(found.clone());
    }
    let named: Vec<&Application> =
        known.iter().filter(|application| application.name.eq_ignore_ascii_case(wanted)).collect();
    match named.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(unknown(wanted)),
        _ => Err(ambiguous(wanted)),
    }
}

pub fn scratch(shared: &Shared, person: &Principal, label: &str) -> ApiResult<Places> {
    let owner = person.owner();
    let key = crate::auth::session::hashed(&format!("{owner}\n{label}"));
    let name = format!("{}-{}", super::NAME, key.chars().take(SCRATCH_LETTERS).collect::<String>());
    let made = orchestrator::worktree(None, &shared.backend.data, "", None, &name, owner).map_err(ApiError::failed)?;
    Ok((made, Vec::new(), Vec::new()))
}

fn brought(shared: &Shared, application: &Application, id: &str) -> ApiResult<Option<PathBuf>> {
    let runtime = tokio::runtime::Handle::try_current().map_err(ApiError::failed)?;
    let found = runtime.block_on(shared.backend.orchestrator.repository_folder(application, id));
    found.map_err(|why| ApiError::busy(said(why.clone(), why.clone(), why)))
}

pub fn workspace(shared: &Shared, person: &Principal, id: &str, wanted: Option<&str>) -> ApiResult<Places> {
    let data = &shared.backend.data;
    let owner = person.owner();
    let branch = format!("{}/{id}", super::NAME);
    let made = |repo: Option<&Path>, folder: &str| {
        orchestrator::worktree(repo, data, &branch, None, folder, owner).map_err(ApiError::failed)
    };
    let name = format!("{}-{id}", super::NAME);
    let Some(wanted) = wanted else { return Ok((made(None, &name)?, Vec::new(), Vec::new())) };
    let application = application(shared, person, wanted)?;
    let (mut places, mut read) = (Vec::new(), Vec::new());
    for (at, repository) in application.repositories.iter().enumerate() {
        let Some(directory) = brought(shared, &application, &repository.id)? else { continue };
        if repository.read_only {
            let copy = orchestrator::detached_copy(&directory, data, &format!("{name}-{at}")).map_err(ApiError::failed)?;
            read.push(copy.unwrap_or(directory));
        } else if orchestrator::kinds::in_place(&repository.kind) {
            places.push(directory);
        } else {
            places.push(made(Some(&directory), &format!("{name}-{at}"))?);
        }
    }
    let mut places = places.into_iter();
    let first = match places.next() {
        Some(first) => first,
        None => made(None, &name)?,
    };
    Ok((first, places.collect(), read))
}
