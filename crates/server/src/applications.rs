use std::collections::BTreeMap;
use std::path::Path;

use axum::extract::{Path as UrlPath, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::principal::Principal;
use serde_json::Value;
use store::{Application, Binding, Bindings, Choice, Environment, Fields, Repository};

use crate::attachments::random_id;
use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::{Ctx, Shared};

fn trimmed(text: &str) -> String {
    text.trim().to_owned()
}

fn repository(found: Repository, known: &Known) -> ApiResult<Repository> {
    let declared = &known.fields;
    let directory = trimmed(&found.directory);
    if directory.is_empty() {
        return Err(ApiError::bad(said(
            "Choose the folder of each repository.",
            "Elige la carpeta de cada repositorio.",
            "Escolha a pasta de cada repositório.",
        )));
    }
    let elsewhere = known.elsewhere.iter().any(|(id, kept)| *id == found.id && *kept == directory);
    if !elsewhere && !Path::new(&directory).is_dir() {
        return Err(ApiError::bad(said(
            format!("The folder {directory} does not exist."),
            format!("La carpeta {directory} no existe."),
            format!("A pasta {directory} não existe."),
        )));
    }
    let id = Some(trimmed(&found.id)).filter(|id| store::plain_id(id)).map_or_else(random_id, Ok)?;
    let mut fields: BTreeMap<String, Value> = BTreeMap::new();
    for (name, value) in &found.fields {
        let kept = orchestrator::kinds::normalized(declared, name, value).map_err(|why| ApiError::bad(said(why.clone(), why.clone(), why)))?;
        if let Some(kept) = kept {
            fields.insert(name.clone(), kept);
        }
    }
    Ok(Repository { id, directory, kind: trimmed(&found.kind), bindings: bound(found.bindings), read_only: found.read_only, fields })
}


fn variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
}

fn environment(given: Environment) -> ApiResult<Environment> {
    let mut kept = Environment::new();
    for (name, value) in given {
        let name = trimmed(&name);
        if name.is_empty() {
            continue;
        }
        if !variable_name(&name) {
            return Err(ApiError::bad(said(
                format!("{name} is not a valid environment variable name: use letters, digits and _."),
                format!("{name} no es un nombre válido de variable de entorno: usa letras, dígitos y _."),
                format!("{name} não é um nome válido de variável de ambiente: use letras, dígitos e _."),
            )));
        }
        kept.insert(name, value);
    }
    Ok(kept)
}

fn chosen(given: Fields) -> Fields {
    given
        .into_iter()
        .map(|(key, choice)| (trimmed(&key), Choice { value: trimmed(&choice.value), label: trimmed(&choice.label) }))
        .filter(|(key, choice)| !key.is_empty() && !choice.value.is_empty())
        .collect()
}

fn bound(given: Bindings) -> Bindings {
    given
        .into_iter()
        .map(|(capability, binding)| {
            let mut more: Vec<Choice> = Vec::new();
            for choice in binding.more {
                let value = trimmed(&choice.value);
                if !value.is_empty() && value != binding.value.trim() && !more.iter().any(|known| known.value == value)
                {
                    more.push(Choice { value, label: trimmed(&choice.label) });
                }
            }
            let profiles: Vec<Fields> =
                binding.profiles.into_iter().map(chosen).filter(|profile| !profile.is_empty()).collect();
            let binding = Binding {
                connection: trimmed(&binding.connection),
                value: trimmed(&binding.value),
                label: trimmed(&binding.label),
                more,
                fields: chosen(binding.fields),
                profiles,
            };
            (trimmed(&capability), binding)
        })
        .filter(|(capability, binding)| !capability.is_empty() && binding.is_set())
        .collect()
}

const UNSAVED: &str = "unsaved";

pub struct Known {
    pub workflows: Vec<String>,
    pub skills: Vec<String>,
    pub fields: Vec<orchestrator::kinds::RepositoryField>,
    pub elsewhere: Vec<(String, String)>,
}

fn kept_elsewhere(shared: &Shared, id: &str) -> Vec<(String, String)> {
    let known = shared.backend.store.shared().then(|| shared.backend.store.application(id).ok().flatten()).flatten();
    let listed = known.map(|application| application.repositories).unwrap_or_default();
    listed.into_iter().map(|repository| (repository.id, repository.directory)).collect()
}

impl Known {
    pub fn of(shared: &Shared, application: &Application) -> Known {
        let orchestrator = &shared.backend.orchestrator;
        let listed: Vec<Value> = application
            .repositories
            .iter()
            .map(|repository| serde_json::json!({ "id": UNSAVED, "directory": repository.directory.trim() }))
            .collect();
        let within = serde_json::json!({ "application": { "repositories": listed } });
        Known {
            workflows: orchestrator.workflows_within(&within),
            skills: orchestrator.skills_within(&within),
            fields: orchestrator::kinds::fields(shared.language()),
            elsewhere: kept_elsewhere(shared, &application.id),
        }
    }
}

fn normalized_work(application: &mut Application) {
    application.instructions = trimmed(&application.instructions);
    let mut skills: Vec<String> = Vec::new();
    for skill in application.skills.iter().map(|skill| trimmed(skill)).filter(|skill| !skill.is_empty()) {
        if !skills.contains(&skill) {
            skills.push(skill);
        }
    }
    application.skills = skills;
    application.workflow = trimmed(&application.workflow);
}

fn known_work(application: &Application, known: &Known) -> ApiResult<()> {
    let wanted = &application.workflow;
    if !wanted.is_empty() && !known.workflows.contains(wanted) {
        return Err(ApiError::bad(said(
            format!("There is no workflow {wanted}."),
            format!("No existe el workflow {wanted}."),
            format!("Não há o workflow {wanted}."),
        )));
    }
    match application.skills.iter().find(|skill| !known.skills.contains(skill)) {
        Some(missing) => Err(ApiError::bad(said(
            format!("There is no skill {missing}."),
            format!("No existe la skill {missing}."),
            format!("Não há a skill {missing}."),
        ))),
        None => Ok(()),
    }
}

pub fn checked(mut application: Application, known: &Known) -> ApiResult<Application> {
    application.name = trimmed(&application.name);
    if application.name.is_empty() {
        return Err(ApiError::bad(said(
            "Give the application a name.",
            "Dale un nombre a la aplicación.",
            "Dê um nome à aplicação.",
        )));
    }
    normalized_work(&mut application);
    known_work(&application, known)?;
    application.bindings = bound(application.bindings);
    application.env = environment(application.env)?;
    let mut kept: Vec<Repository> = Vec::new();
    for found in application.repositories {
        let mut found = repository(found, known)?;
        if kept.iter().any(|known| known.id == found.id) {
            found.id = random_id()?;
        }
        kept.push(found);
    }
    application.repositories = kept;
    Ok(application)
}

fn parsed(body: Value) -> ApiResult<Application> {
    serde_json::from_value(body).map_err(|error| {
        ApiError::bad(said(
            format!("The application came incomplete: {error}"),
            format!("La aplicación llegó incompleta: {error}"),
            format!("A aplicação veio incompleta: {error}"),
        ))
    })
}

pub fn visible(shared: &Shared, person: &Principal) -> ApiResult<Vec<Application>> {
    let mut found = Vec::new();
    for application in shared.backend.store.applications()? {
        let owner = shared.backend.store.owner_of(store::ownership::APPLICATION, &application.id)?;
        if !crate::scope::shared_mode() || crate::scope::may_see(shared, person, &owner)? {
            found.push(application);
        }
    }
    Ok(found)
}

pub fn reached(shared: &Shared, person: &Principal) -> ApiResult<Vec<Application>> {
    let mut found = visible(shared, person)?;
    let theirs = shared.backend.store.owned_ids(store::ownership::APPLICATION, person.owner())?;
    let seen = |application: &Application, found: &[Application]| found.iter().any(|known| known.id == application.id);
    for application in shared.backend.store.applications()? {
        if theirs.contains(&application.id) && !seen(&application, &found) {
            found.push(application);
        }
    }
    Ok(found)
}

pub fn seen(shared: &Shared, person: &Principal, id: &str) -> ApiResult<Option<Application>> {
    Ok(reached(shared, person)?.into_iter().find(|application| application.id == id))
}

pub async fn all(shared: &Shared, owner: &str) -> ApiResult<Vec<Application>> {
    let theirs = shared.backend.store.owned_ids(store::ownership::APPLICATION, owner)?;
    Ok(shared
        .backend
        .store
        .applications()?
        .into_iter()
        .filter(|application| theirs.contains(&application.id))
        .collect())
}

pub fn snapshot(shared: &Shared, application: &Application) -> ApiResult<Value> {
    Ok(orchestrator::application_snapshot(&shared.backend.store, application))
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let found = all(&ctx, person.owner()).await?;
    Ok(reply(found.iter().map(|application| shown(&ctx, application)).collect::<ApiResult<Vec<Value>>>()?))
}

fn shown(shared: &Shared, application: &Application) -> ApiResult<Value> {
    let mut told = serde_json::to_value(application).map_err(ApiError::failed)?;
    told["revision"] = application.revision().into();
    told["inGroup"] = shared.backend.store.owner_of(store::ownership::APPLICATION, &application.id)?.into();
    Ok(told)
}

fn changed_meanwhile() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "overtaken",
        said(
            "This application changed meanwhile. Open it again to see how it is now.",
            "Esta aplicación cambió mientras tanto. Ábrela de nuevo para ver cómo está ahora.",
            "Esta aplicação mudou nesse meio tempo. Abra de novo para ver como está agora.",
        ),
    )
}

fn keep(ctx: &Ctx, application: &Application) {
    let (orchestrator, application) = (ctx.backend.orchestrator.clone(), application.clone());
    tokio::spawn(async move { orchestrator.keep_repositories(&application).await });
}

pub async fn create(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let owner = crate::scope::chosen_owner(&ctx, &person, body["owner"].as_str())?;
    let mut application = parsed(body)?;
    application.id = random_id()?;
    let application = crate::workspaces::cloned(&ctx, &owner, application).await?;
    let known = Known::of(&ctx, &application);
    let application = checked(application, &known)?;
    ctx.backend.store.save_application(&application)?;
    ctx.backend.store.set_owner(store::ownership::APPLICATION, &application.id, &owner)?;
    keep(&ctx, &application);
    Ok(reply(shown(&ctx, &application)?))
}

fn moved_to(shared: &Shared, person: &Principal, owner: &str, wanted: Option<&str>) -> ApiResult<String> {
    let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty() && *wanted != owner) else {
        return Ok(owner.to_owned());
    };
    if !crate::scope::manages(shared, person.owner(), owner)? {
        return Err(crate::scope::not_allowed());
    }
    if let Some(domain::tenancy::Owner::Group(group)) = domain::tenancy::Owner::parse(wanted) {
        shared.backend.store.group(&group)?.ok_or_else(crate::groups::unknown_group)?;
    }
    crate::scope::chosen_owner(shared, person, Some(wanted))
}

pub async fn update(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let kept = ctx.backend.store.application(&id)?.ok_or_else(|| {
        ApiError::missing(said("There is no such application.", "No existe esa aplicación.", "Não há essa aplicação."))
    })?;
    let seen = body["revision"].as_str().map(str::to_owned);
    if seen.as_ref().is_some_and(|seen| *seen != kept.revision()) {
        return Err(changed_meanwhile());
    }
    let wanted = body["owner"].as_str().map(str::to_owned);
    let mut application = parsed(body)?;
    application.id = id;
    let owner = ctx.backend.store.owner_of(store::ownership::APPLICATION, &application.id)?;
    let next = moved_to(&ctx, &person, &owner, wanted.as_deref())?;
    if next != owner {
        crate::workspaces::leaving(&ctx, &owner, &mut application)?;
    }
    let application = crate::workspaces::cloned(&ctx, &next, application).await?;
    let known = Known::of(&ctx, &application);
    let application = checked(application, &known)?;
    if !ctx.backend.store.save_application_at(&application, seen.as_deref())? {
        return Err(changed_meanwhile());
    }
    if next != owner {
        ctx.backend.store.set_owner(store::ownership::APPLICATION, &application.id, &next)?;
        tracing::info!(target: "audit", application = %application.id, from = %owner, to = %next, "applications.moved");
    }
    keep(&ctx, &application);
    Ok(reply(shown(&ctx, &application)?))
}

pub async fn remove(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>) -> ApiResult<Response> {
    ctx.backend.store.forget_owner(store::ownership::APPLICATION, &id)?;
    if !ctx.backend.store.delete_application(&id)? {
        return Err(ApiError::missing(said(
            "There is no such application.",
            "No existe esa aplicación.",
            "Não há essa aplicação.",
        )));
    }
    Ok(done())
}
