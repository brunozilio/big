use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use connectors::contracts;
use domain::principal::UserId;
use domain::tenancy::Owner;
use orchestrator::places::{names, repository};
use serde_json::json;
use store::{Application, Repository};

use crate::attachments::random_id;
use crate::error::{ApiError, ApiResult, said};
use crate::state::{Ctx, Shared};

pub use orchestrator::places::repository::{CREDENTIALS_PATH, HELPER_COMMAND};

const BEARER: &str = "Bearer ";

pub fn root(shared: &Shared, owner: &str) -> PathBuf {
    names::path(&shared.backend.data, &names::area(owner))
}

fn wants_clone(repository: &Repository, remote: &str) -> bool {
    !repository.text(remote).trim().is_empty()
        && (repository.directory.trim().is_empty() || !Path::new(&repository.directory).is_dir())
}

pub fn https_only(remote: &str) -> ApiResult<()> {
    let fine = url::Url::parse(remote).is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some());
    if fine {
        return Ok(());
    }
    Err(ApiError::bad(said(
        "The repository address must start with https://.",
        "La dirección del repositorio debe empezar con https://.",
        "O endereço do repositório precisa começar com https://.",
    )))
}

fn lending(shared: &Shared, owner: &str, application: &Application, repository: &Repository, capability: &str) -> Option<String> {
    if capability.is_empty() {
        return None;
    }
    let theirs = shared.backend.store.connections_of(owner).ok()?;
    if let Some(binding) = repository.bound(capability).or_else(|| application.bound(capability)) {
        return theirs.into_iter().find(|record| record.id == binding.connection).map(|record| record.id);
    }
    theirs.into_iter().find(|record| record.capabilities.iter().any(|name| name == capability)).map(|r| r.id)
}

fn helper(shared: &Shared, owner: &str, connection: Option<&str>) -> ApiResult<String> {
    let Some(connection) = connection else { return Ok(String::new()) };
    let server = format!("http://127.0.0.1:{}", shared.port);
    Ok(orchestrator::places::repository::helper(&shared.backend.store, &server, owner, connection)?)
}

fn clone(remote: &str, folder: &Path, helper: &str, owner: &str) -> ApiResult<()> {
    orchestrator::places::repository::clone(remote, folder, helper, owner).map_err(|told| {
        ApiError::bad(said(
            format!("The repository could not be cloned: {told}"),
            format!("No se pudo clonar el repositorio: {told}"),
            format!("Não foi possível clonar o repositório: {told}"),
        ))
    })
}

pub fn identified(shared: &Shared, application: &mut Application) -> ApiResult<()> {
    let stored = shared.backend.store.application(&application.id)?;
    let known: Vec<String> = stored.into_iter().flat_map(|stored| stored.repositories).map(|found| found.id).collect();
    for repository in &mut application.repositories {
        let id = repository.id.trim();
        repository.id = if store::plain_id(id) && known.iter().any(|kept| kept == id) { id.to_owned() } else { random_id()? };
    }
    Ok(())
}

fn outside() -> ApiError {
    ApiError::bad(said(
        "Choose a folder inside your workspaces, or give the address of the repository.",
        "Elige una carpeta dentro de tus espacios de trabajo o indica la dirección del repositorio.",
        "Escolha uma pasta dentro dos seus espaços de trabalho ou informe o endereço do repositório.",
    ))
}

pub fn within_area(shared: &Shared, owner: &str, application: &Application) -> ApiResult<()> {
    if !orchestrator::area::enforced() {
        return Ok(());
    }
    for repository in &application.repositories {
        let directory = Path::new(repository.directory.trim());
        let allowed = directory.as_os_str().is_empty()
            || orchestrator::area::holds(&shared.backend.data, owner, directory)
            || (shared.backend.store.shared() && orchestrator::area::elsewhere(owner, &repository.id, directory));
        if !allowed {
            return Err(outside());
        }
    }
    Ok(())
}

pub fn leaving(shared: &Shared, owner: &str, application: &mut Application) -> ApiResult<()> {
    if !orchestrator::area::enforced() {
        return Ok(());
    }
    let declared = orchestrator::kinds::fields(shared.language());
    let remote = declared.into_iter().find(|field| field.kind == orchestrator::kinds::REMOTE).map(|field| field.key);
    let area = root(shared, owner);
    for repository in &mut application.repositories {
        if !Path::new(repository.directory.trim()).starts_with(&area) {
            continue;
        }
        if remote.as_deref().is_none_or(|key| repository.text(key).trim().is_empty()) {
            return Err(ApiError::bad(said(
                "Give the address of every repository before moving the application.",
                "Indica la dirección de cada repositorio antes de mover la aplicación.",
                "Informe o endereço de cada repositório antes de mover a aplicação.",
            )));
        }
        repository.directory = String::new();
    }
    Ok(())
}

async fn reached(application: &Application, field: &str) -> ApiResult<()> {
    if !orchestrator::area::enforced() {
        return Ok(());
    }
    let listed = application.repositories.iter().map(|repository| repository.text(field).trim().to_owned());
    let remotes: Vec<String> = listed.filter(|remote| !remote.is_empty()).collect();
    let checking = move || remotes.iter().try_for_each(|remote| repository::checked(remote));
    let checked = tokio::task::spawn_blocking(checking).await.map_err(ApiError::failed)?;
    checked.map_err(|told| {
        ApiError::bad(said(
            format!("The repository address is not allowed: {told}"),
            format!("La dirección del repositorio no está permitida: {told}"),
            format!("O endereço do repositório não é permitido: {told}"),
        ))
    })
}

pub async fn cloned(shared: &Shared, owner: &str, mut application: Application) -> ApiResult<Application> {
    identified(shared, &mut application)?;
    within_area(shared, owner, &application)?;
    let declared = orchestrator::kinds::fields(shared.language());
    let Some(field) = declared.into_iter().find(|field| field.kind == orchestrator::kinds::REMOTE) else { return Ok(application) };
    reached(&application, &field.key).await?;
    let mut work = Vec::new();
    let found = application.clone();
    for repository in application.repositories.iter_mut().filter(|repository| wants_clone(repository, &field.key)) {
        https_only(repository.text(&field.key).trim())?;
        let folder = names::path(&shared.backend.data, &names::workspace(owner, &repository.id));
        let connection = lending(shared, owner, &found, repository, &field.suggests);
        let helper = helper(shared, owner, connection.as_deref())?;
        repository.directory = folder.to_string_lossy().into_owned();
        if !folder.join(".git").exists() {
            work.push((repository.text(&field.key).trim().to_owned(), folder, helper));
        }
    }
    for (remote, folder, helper) in work {
        let owner = owner.to_owned();
        let cloning = move || clone(&remote, &folder, &helper, &owner);
        tokio::task::spawn_blocking(cloning).await.map_err(ApiError::failed)??;
    }
    Ok(application)
}

const FORWARDED: [&str; 4] = ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip"];

fn from_here(extensions: &axum::http::Extensions, headers: &HeaderMap) -> bool {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>();
    peer.is_some_and(|ConnectInfo(peer)| peer.ip().to_canonical().is_loopback())
        && !FORWARDED.iter().any(|name| headers.contains_key(*name))
}

fn may_borrow(shared: &Shared, owner: &str, connection: &str) -> ApiResult<bool> {
    let store = &shared.backend.store;
    let person = crate::scope::shared_mode() && Owner::parse(owner).is_none();
    if person && store.user(&UserId(owner.to_owned()))?.is_none() {
        return Ok(false);
    }
    Ok(store.connections_of(owner)?.iter().any(|record| record.id == connection))
}

fn lent_to(ctx: &Ctx, token: &str) -> ApiResult<Option<String>> {
    let store = &ctx.backend.store;
    let now = repository::now();
    let Some((owner, connection)) = store.loan(token, now)? else { return Ok(None) };
    if !may_borrow(ctx, &owner, &connection)? {
        store.revoke_loan(token)?;
        return Ok(None);
    }
    store.renew_loan(token, now.saturating_add(repository::lasting()), now)?;
    Ok(Some(connection))
}

pub async fn credentials(
    State(ctx): State<Ctx>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
) -> ApiResult<Response> {
    let missing = || ApiError::missing(said("Unknown token.", "Token desconocido.", "Token desconhecido."));
    let sent = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let token = sent.and_then(|value| value.strip_prefix(BEARER)).filter(|_| from_here(&extensions, &headers));
    let connection = lent_to(&ctx, token.ok_or_else(missing)?)?.ok_or_else(missing)?;
    let record = ctx.backend.store.connection(&connection)?.ok_or_else(missing)?;
    let url = query.get("url").cloned().unwrap_or_default();
    let key = format!("{}:{}", brand::connectors::MARKER.get(), random_id()?);
    let hub = &ctx.backend.connectors;
    let asked = json!({ "url": url });
    let lender = crate::calls::connection(&record);
    let offered = hub.offered_to(&lender).await?;
    let action = contracts::credential_action(&offered.actions).ok_or_else(missing)?;
    let found = hub.call(&lender, &record.settings, action, &asked, &key).await?;
    let (user, password) =
        (found["username"].as_str().unwrap_or_default(), found["password"].as_str().unwrap_or_default());
    if user.is_empty() || password.is_empty() {
        return Ok((StatusCode::NOT_FOUND, "").into_response());
    }
    let text = format!("username={user}\npassword={password}\n");
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_repositories_are_cloned_by_the_server() {
        assert!(https_only("https://github.com/acme/loja.git").is_ok());
        assert!(https_only("file:///etc").is_err());
        assert!(https_only("git@github.com:acme/loja.git").is_err());
        assert!(https_only("http://github.com/acme/loja").is_err());
    }

    #[test]
    fn a_repository_with_a_remote_and_no_folder_is_cloned() {
        let mut repository = Repository { fields: [("remote".to_owned(), serde_json::json!("https://x/y"))].into(), ..Repository::default() };
        assert!(wants_clone(&repository, "remote"));
        repository.fields.remove("remote");
        assert!(!wants_clone(&repository, "remote"));
    }
}
