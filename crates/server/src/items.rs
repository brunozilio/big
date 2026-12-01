use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use connectors::ProviderDescriptor;
use domain::principal::Principal;
use domain::workflow::{ItemId, StepState};
use orchestrator::ItemSummary;
use serde_json::{Map, Value, json};
use store::{Application, ConnectionRecord};

use crate::blocks::{self, Place};
use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::item_sources::Resolved;
use crate::item_view::{self, Known};
use crate::marks::iso;
use crate::state::{Ctx, Shared};

const MOST_TITLE: usize = 120;
const BRANCH: &str = "branch";
const KINDS: [&str; 1] = [BRANCH];

struct Context {
    connections: Vec<ConnectionRecord>,
    stale: Vec<String>,
    descriptors: Vec<ProviderDescriptor>,
    described: HashMap<(String, String), Value>,
    roles: HashMap<(String, String), Value>,
    archived: HashMap<String, i64>,
    queued: HashSet<ItemId>,
}

fn with_archive(mut value: Value, archived: &HashMap<String, i64>, id: &ItemId) -> Value {
    value["archivedAt"] = archived.get(id.as_str()).map_or(Value::Null, |at| json!(iso(*at)));
    value
}

fn with_queue(mut value: Value, queued: &HashSet<ItemId>, id: &ItemId, language: domain::Language) -> Value {
    if value["attention"].is_null() && queued.contains(id) {
        value["attention"] = item_view::queued(language);
    }
    value
}

impl Context {
    fn load(shared: &Shared) -> ApiResult<Context> {
        let connections = shared.backend.store.connections()?;
        Ok(Context {
            stale: stale(shared, &connections),
            connections,
            descriptors: shared.backend.connectors.descriptors().into_iter().cloned().collect(),
            described: HashMap::new(),
            roles: HashMap::new(),
            archived: shared.backend.store.archived_items()?,
            queued: shared.backend.orchestrator.queued()?.into_iter().map(|queued| queued.item).collect(),
        })
    }

    fn described(&mut self, shared: &Shared, workflow: &str, within: &Value) -> Value {
        let found = self.described.entry(keyed(workflow, within));
        found.or_insert_with(|| shared.backend.orchestrator.describe_within(workflow, within)).clone()
    }

    fn roles(&mut self, shared: &Shared, workflow: &str, within: &Value) -> Value {
        let found = self.roles.entry(keyed(workflow, within));
        found.or_insert_with(|| roles(shared, workflow, within)).clone()
    }

    fn item(&mut self, shared: &Shared, summary: &ItemSummary) -> ApiResult<Value> {
        let item = shared.backend.orchestrator.item(&summary.id)?;
        let within = within_item(item.as_ref());
        let described = self.described(shared, &summary.workflow, &within);
        let output = item.as_ref().and_then(|item| shared.backend.orchestrator.output_of(item));
        let known = Known {
            connections: &self.connections,
            stale: &self.stale,
            descriptors: &self.descriptors,
            described: &described,
            output: output.as_ref(),
            language: shared.language(),
            trouble: shared.backend.orchestrator.work_trouble(&summary.id),
        };
        let mut value = with_archive(item_view::item(&known, summary, item.as_ref()), &self.archived, &summary.id);
        value = with_queue(value, &self.queued, &summary.id, known.language);
        with_roles(&mut value, self.roles(shared, &summary.workflow, &within));
        value["owner"] = json!(owned_by(shared, item.as_ref()));
        value["creator"] = json!(creator_of(item.as_ref()));
        Ok(shared.stamps.stamp(value, summary.updated_at))
    }
}

pub fn within(application: Option<&str>) -> Value {
    application.filter(|id| !id.is_empty()).map_or(Value::Null, |id| json!({ "application": { "id": id } }))
}

fn within_item(item: Option<&domain::workflow::WorkItem>) -> Value {
    item.map_or(Value::Null, |item| json!({ "application": item.input["application"] }))
}

fn keyed(workflow: &str, within: &Value) -> (String, String) {
    let application = within["application"]["id"].as_str().unwrap_or_default();
    (workflow.to_owned(), application.to_owned())
}

fn roles(shared: &Shared, workflow: &str, within: &Value) -> Value {
    let orchestrator = &shared.backend.orchestrator;
    json!({ "groups": orchestrator.groups(workflow, within), "aside": orchestrator.aside(workflow, within) })
}

fn with_roles(value: &mut Value, roles: Value) {
    value["groups"] = roles["groups"].clone();
    value["aside"] = roles["aside"].clone();
}

fn creator_of(item: Option<&domain::workflow::WorkItem>) -> String {
    item.and_then(|item| item.input["creator"].as_str().map(str::to_owned)).unwrap_or_default()
}

fn owned_by(shared: &Shared, item: Option<&domain::workflow::WorkItem>) -> String {
    item.map_or_else(
        || domain::principal::LOCAL_USER.to_owned(),
        |item| orchestrator::owners::of(&shared.backend.store, item),
    )
}

fn stale(shared: &Shared, connections: &[ConnectionRecord]) -> Vec<String> {
    let Some(health) = shared.backend.orchestrator.health() else { return Vec::new() };
    let lost = |record: &&ConnectionRecord| {
        matches!(
            health.state(&domain::connection::ConnectionId::from(record.id.as_str())),
            sync::ConnectionState::NeedsReconnect { .. }
        )
    };
    connections.iter().filter(lost).map(|record| record.id.clone()).collect()
}

struct Origin<'a> {
    sources: Vec<Value>,
    git: Map<String, Value>,
    application: Option<&'a Application>,
    title: Option<String>,
    kind: Option<String>,
}

fn filled(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
}

pub(crate) fn declared_kinds(shared: &Shared) -> Vec<String> {
    let connectors = &shared.backend.connectors;
    let defaults = connectors::picks::defaults();
    let mut kinds: Vec<String> = KINDS.iter().map(|kind| (*kind).to_owned()).collect();
    for descriptor in connectors.descriptors() {
        let look = connectors.presentation(&descriptor.key, shared.language()).unwrap_or_default();
        let capabilities: Vec<String> = descriptor.capabilities.iter().map(|capability| capability.as_str().to_owned()).collect();
        for spec in connectors::picks::declared(&look, &capabilities, &defaults) {
            if let Some(kind) = spec.source().filter(|kind| !kinds.iter().any(|had| had == kind)) {
                kinds.push(kind.to_owned());
            }
        }
    }
    kinds
}

fn source(found: &Value, kinds: &[String]) -> ApiResult<Value> {
    let kind = found["kind"].as_str().unwrap_or_default();
    if !kinds.iter().any(|known| known == kind) {
        return Err(ApiError::bad(said(
            format!("Unknown source {kind}."),
            format!("No conozco el origen {kind}."),
            format!("Não conheço a origem {kind}."),
        )));
    }
    let subject = filled(&found["subject"]).ok_or_else(|| {
        ApiError::bad(said(
            "Give the reference of each source.",
            "Indica la referencia de cada origen.",
            "Diga a referência de cada origem.",
        ))
    })?;
    let mut kept = json!({ "kind": kind, "connection": filled(&found["connection"]), "subject": subject });
    if let Some(repository) = filled(&found["repository"]) {
        kept["repository"] = json!(repository);
    }
    Ok(kept)
}

fn git(body: &Value) -> Map<String, Value> {
    let mut kept = Map::new();
    for (repository, wanted) in body["git"].as_object().into_iter().flatten() {
        let mut entry = Map::new();
        for name in ["base", "head"] {
            if let Some(found) = filled(&wanted[name]) {
                entry.insert(name.to_owned(), json!(found));
            }
        }
        if !entry.is_empty() {
            kept.insert(repository.clone(), Value::Object(entry));
        }
    }
    kept
}

impl<'a> Origin<'a> {
    fn read(body: &Value, application: Option<&'a Application>, kinds: &[String]) -> ApiResult<Origin<'a>> {
        let listed = body["sources"].as_array().map(Vec::as_slice).unwrap_or_default();
        let sources = listed.iter().map(|found| source(found, kinds)).collect::<ApiResult<Vec<_>>>()?;
        Ok(Origin { sources, git: git(body), application, title: None, kind: None })
    }

    fn primary(&self) -> &str {
        self.sources.first().and_then(|source| source["kind"].as_str()).unwrap_or("text")
    }

    async fn resolve(&mut self, shared: &Shared, owner: &str, applications: &'a [Application]) -> ApiResult<()> {
        for at in 0..self.sources.len() {
            let kind = self.sources[at]["kind"].as_str().unwrap_or_default().to_owned();
            if kind == BRANCH {
                self.branch(at)?;
                continue;
            }
            let Some(spec) = crate::item_sources::resolver(shared, &kind) else { continue };
            let found = crate::item_sources::resolve(shared, owner, &spec, (&self.sources[at], self.application)).await?;
            if let Some(found) = found {
                self.adopt(applications, at, found)?;
            }
        }
        self.checked()
    }

    fn adopt(&mut self, applications: &'a [Application], at: usize, found: Resolved) -> ApiResult<()> {
        let repository = match found.repo.as_deref() {
            Some(repo) => self.repository_of(applications, repo)?,
            None => filled(&self.sources[at]["repository"]),
        };
        let source = &mut self.sources[at];
        source["connection"] = json!(found.connection);
        if let Some(subject) = found.subject {
            source["subject"] = json!(subject);
        }
        if let Some(repository) = repository {
            source["repository"] = json!(repository);
            let entry = self.git.entry(repository).or_insert_with(|| json!({}));
            for (name, branch) in found.heads {
                entry[name] = branch;
            }
        }
        self.title = self.title.take().or(found.title);
        self.kind = self.kind.take().or(found.kind);
        Ok(())
    }

    fn repository_of(&mut self, applications: &'a [Application], repo: &str) -> ApiResult<Option<String>> {
        let among = self.application.map_or(applications, std::slice::from_ref);
        if among.is_empty() {
            return Ok(Some(String::new()));
        }
        let (application, repository) = crate::item_sources::matching(among, repo).ok_or_else(|| {
            ApiError::bad(said(
                format!("No application repository matches {repo}."),
                format!("Ningún repositorio de las aplicaciones corresponde a {repo}."),
                format!("Nenhum repositório das aplicações corresponde a {repo}."),
            ))
        })?;
        self.application = Some(application);
        Ok(Some(repository.id.clone()))
    }

    fn branch(&mut self, at: usize) -> ApiResult<()> {
        let only = match self.application.map(|application| application.repositories.as_slice()) {
            None => Some(String::new()),
            Some([only]) => Some(only.id.clone()),
            Some(_) => None,
        };
        let repository = filled(&self.sources[at]["repository"]).or(only).ok_or_else(|| {
            ApiError::bad(said(
                "Say which repository the branch is in.",
                "Indica en qué repositorio está el branch.",
                "Diga em qual repositório está o branch.",
            ))
        })?;
        let subject = filled(&self.sources[at]["subject"]).unwrap_or_default();
        self.sources[at]["repository"] = json!(repository);
        let entry = self.git.entry(repository).or_insert_with(|| json!({}));
        if entry.get("head").is_none() {
            entry["head"] = json!(subject);
        }
        Ok(())
    }

    fn follow(&mut self, shared: &Shared, group: Option<&str>, applications: &'a [Application]) -> ApiResult<()> {
        let Some(group) = group.filter(|_| self.application.is_none()) else { return Ok(()) };
        let mut held = Vec::new();
        for application in applications {
            if shared.backend.store.owns(store::ownership::APPLICATION, &application.id, group)? {
                held.push(application);
            }
        }
        if let [only] = held.as_slice() {
            self.application = Some(only);
        }
        Ok(())
    }

    fn checked(&self) -> ApiResult<()> {
        let Some(application) = self.application else { return Ok(()) };
        let known = |id: &String| application.repositories.iter().any(|repository| &repository.id == id);
        match self.git.keys().find(|id| !known(id)) {
            Some(_) => Err(ApiError::bad(said(
                "One of the chosen repositories is not from that application.",
                "Uno de los repositorios elegidos no es de esa aplicación.",
                "Um dos repositórios escolhidos não é dessa aplicação.",
            ))),
            None => Ok(()),
        }
    }
}

pub fn all(shared: &Shared) -> ApiResult<Vec<Value>> {
    let mut context = Context::load(shared)?;
    let summaries = shared.backend.orchestrator.items()?;
    let top = summaries.iter().filter(|summary| summary.parent.is_none());
    let mut listed: Vec<Value> = top.map(|summary| context.item(shared, summary)).collect::<ApiResult<_>>()?;
    listed.sort_by(|left, right| right["createdAt"].as_str().cmp(&left["createdAt"].as_str()));
    Ok(listed)
}

pub fn tell(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    let _turn = shared.stamps.in_turn();
    match shown(shared, id)? {
        Some(item) => {
            if shared.stamps.news(&item) {
                shared.live.item(item);
            }
        }
        None => {
            if shared.backend.orchestrator.item(id)?.is_none() && shared.stamps.forget(id.as_str()) {
                shared.live.removed(id.as_str());
            }
        }
    }
    Ok(())
}

fn shown(shared: &Shared, id: &ItemId) -> ApiResult<Option<Value>> {
    let Some(summary) = shared.backend.orchestrator.summary(id)? else { return Ok(None) };
    if summary.parent.is_some() {
        return Ok(None);
    }
    let mut context = Context::load(shared)?;
    let item = shared.backend.orchestrator.item(id)?;
    let within = within_item(item.as_ref());
    let described = context.described(shared, &summary.workflow, &within);
    let output = item.as_ref().and_then(|item| shared.backend.orchestrator.output_of(item));
    let known = Known {
        connections: &context.connections,
        stale: &context.stale,
        descriptors: &context.descriptors,
        described: &described,
        output: output.as_ref(),
        language: shared.language(),
        trouble: shared.backend.orchestrator.work_trouble(id),
    };
    let mut value = with_archive(item_view::item(&known, &summary, item.as_ref()), &context.archived, id);
    value = with_queue(value, &context.queued, id, known.language);
    with_roles(&mut value, context.roles(shared, &summary.workflow, &within));
    value["owner"] = json!(owned_by(shared, item.as_ref()));
    value["creator"] = json!(creator_of(item.as_ref()));
    Ok(Some(shared.stamps.stamp(value, summary.updated_at)))
}

pub async fn list(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let space = query.get("application").map(String::as_str).filter(|id| !id.is_empty());
    let within = |item: &Value| space.is_none_or(|id| item["application"]["id"] == id);
    let mine: Vec<Value> =
        all(&ctx)?.into_iter().filter(|item| item["creator"] == person.owner() && within(item)).collect();
    Ok(reply(mine))
}

fn spaced(shared: &Shared, names: &[String], wanted: &str, kind: &str, within: &Value) -> Option<String> {
    let known = names.iter().find(|name| name.as_str() == wanted)?;
    let accepted = shared.backend.orchestrator.accepts(known, within);
    (accepted.is_empty() || accepted.iter().any(|name| name == kind)).then(|| known.clone())
}

fn workflow(shared: &Shared, body: &Value, origin: &Origin<'_>, input: &Value) -> ApiResult<String> {
    let within = json!({ "application": input["application"] });
    let orchestrator = &shared.backend.orchestrator;
    let names = orchestrator.workflows_within(&within);
    if let Some(wanted) = filled(&body["workflow"]) {
        let known = names.contains(&wanted);
        return known.then_some(wanted.clone()).ok_or_else(|| {
            ApiError::bad(said(
                format!("There is no workflow {wanted}."),
                format!("No existe el workflow {wanted}."),
                format!("Não há o workflow {wanted}."),
            ))
        });
    }
    let kind = origin.primary();
    let space = |application: &Application| spaced(shared, &names, &application.workflow, kind, &within);
    if let Some(chosen) = origin.application.and_then(space) {
        return Ok(chosen);
    }
    let accepting: Vec<&String> = names
        .iter()
        .filter(|name| orchestrator.accepts(name, &within).iter().any(|accepted| accepted == kind))
        .collect();
    let default = orchestrator.default_workflow(&within);
    let chosen = |name: &str| default.as_deref() == Some(name);
    let preferred = accepting.iter().find(|name| chosen(name)).or(accepting.first()).copied();
    let fallback = || names.iter().find(|name| chosen(name)).or(names.first());
    preferred.or_else(fallback).cloned().ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed",
            said("No workflow found.", "Ningún workflow encontrado.", "Nenhum workflow encontrado."),
        )
    })
}

fn title(text: &str, origin: &Origin<'_>) -> String {
    let first: String = text.lines().next().unwrap_or_default().chars().take(MOST_TITLE).collect();
    if !first.is_empty() {
        return first;
    }
    let subject = || origin.sources.first().and_then(|source| filled(&source["subject"]));
    origin.title.clone().or_else(subject).unwrap_or_default()
}

fn input(shared: &Shared, body: &Value, origin: &Origin<'_>) -> ApiResult<Value> {
    let text = body["text"].as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() && origin.sources.is_empty() {
        return Err(ApiError::bad(said(
            "Describe the item or choose where it starts from.",
            "Describe el ítem o elige de dónde empieza.",
            "Descreva o item ou escolha de onde ele começa.",
        )));
    }
    let mut input =
        json!({ "title": title(text, origin), "text": text, "attachments": [], "sources": origin.sources });
    if !text.is_empty() {
        input["description"] = json!(text);
    }
    if !origin.git.is_empty() {
        input["git"] = Value::Object(origin.git.clone());
    }
    let application = origin.application;
    if let Some(kind) = &origin.kind {
        input["type"] = json!(kind);
    }
    if let Some(application) = application {
        input["application"] = crate::applications::snapshot(shared, application)?;
    }
    if let Some(model) = body["model"].as_str().filter(|model| !model.is_empty()) {
        input["model"] = json!(model);
    }
    if let Some(agent) = filled(&body["agent"]) {
        input["agent"] = json!(crate::conversations::talker(shared, &agent)?);
    }
    if let Some(effort) = crate::models::tuning(body)? {
        input["effort"] = json!(effort.cli_value());
    }
    Ok(input)
}

fn chosen<'a>(applications: &'a [Application], body: &Value) -> ApiResult<Option<&'a Application>> {
    let Some(id) = body["application"].as_str().filter(|id| !id.is_empty()) else { return Ok(None) };
    let found = applications.iter().find(|application| application.id == id);
    found.map(Some).ok_or_else(|| {
        ApiError::bad(said(
            "That application no longer exists.",
            "Esa aplicación ya no existe.",
            "Essa aplicação não existe mais.",
        ))
    })
}

pub async fn created(ctx: &Ctx, person: &Principal, body: &Value) -> ApiResult<ItemId> {
    created_within(ctx, person, body, None).await
}

pub async fn created_within(
    ctx: &Ctx,
    person: &Principal,
    body: &Value,
    conversation: Option<&str>,
) -> ApiResult<ItemId> {
    let applications = crate::applications::all(ctx, person.owner()).await?;
    let mut origin = Origin::read(body, chosen(&applications, body)?, &declared_kinds(ctx))?;
    origin.resolve(ctx, person.owner(), &applications).await?;
    let group = crate::own_groups::chosen(ctx, person, body)?;
    origin.follow(ctx, group.as_deref(), &applications)?;
    let mut input = input(ctx, body, &origin)?;
    if let Some(group) = group {
        input["inGroup"] = json!(group);
    }
    input["creator"] = json!(person.owner());
    if let Some(conversation) = conversation {
        input["conversation"] = json!(conversation);
    }
    if input.get("language").is_none_or(Value::is_null) {
        input["language"] = json!(ctx.backend.store.language_for(person.owner())?.code());
    }
    let workflow = workflow(ctx, body, &origin, &input)?;
    let (shared, asking, ids) = (std::sync::Arc::clone(ctx), person.clone(), body["attachments"].clone());
    let reader = orchestrator::owners::workflow_identity(&ctx.backend.store, &workflow, person.owner())?;
    let files = crate::sessions::blocking(move || crate::attachments::referred(&shared, &asking, &ids, &reader)).await?;
    input["attachments"] = json!(files);
    let shared = std::sync::Arc::clone(ctx);
    let models =
        tokio::task::spawn_blocking(move || crate::models::known(&shared)).await.map_err(ApiError::failed)??;
    if models.is_empty() {
        return Err(ApiError::bad(crate::models::none()));
    }
    Ok(ctx.backend.orchestrator.create_item(&workflow, input)?)
}

pub async fn create(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let id = created(&ctx, &person, &body).await?;
    let summary = ctx.backend.orchestrator.summary(&id)?.ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed",
            said("The item is gone.", "El ítem desapareció.", "O item sumiu."),
        )
    })?;
    let item = Context::load(&ctx)?.item(&ctx, &summary)?;
    tell(&ctx, &id)?;
    Ok(reply(item))
}

fn item_id(id: &str) -> ItemId {
    ItemId::from(id)
}

fn known(shared: &Shared, id: &ItemId) -> ApiResult<()> {
    match shared.backend.orchestrator.item(id)? {
        Some(_) => Ok(()),
        None => Err(ApiError::missing(said("There is no such item.", "No existe ese ítem.", "Não há esse item."))),
    }
}

pub async fn grouping(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let orchestrator = &ctx.backend.orchestrator;
    let asked = query.get("application").map(String::as_str).filter(|id| !id.is_empty());
    let seen = asked.map(|id| crate::applications::seen(&ctx, &person, id)).transpose()?.flatten();
    let within = within(seen.as_ref().map(|application| application.id.as_str()));
    let workflow = orchestrator.grouping_workflow(&within);
    let commands = workflow.as_deref().and_then(|workflow| orchestrator.groups(workflow, &within));
    Ok(reply(json!({ "workflow": workflow, "commands": commands })))
}

pub async fn rerun(State(ctx): State<Ctx>, Path(id): Path<String>, body: Option<Json<Value>>) -> ApiResult<Response> {
    let id = item_id(&id);
    known(&ctx, &id)?;
    let step = body.and_then(|Json(body)| body["step"].as_str().map(str::to_owned));
    match step {
        Some(step) => ctx.backend.orchestrator.rewind(&id, &step).await?,
        None => ctx.backend.orchestrator.rerun(&id).await?,
    }
    Ok(done())
}

pub async fn branches(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let id = item_id(&id);
    known(&ctx, &id)?;
    let repository = query.get("repository").map_or("", String::as_str);
    Ok(reply(ctx.backend.orchestrator.base_branches(&id, repository).await?))
}

pub async fn base(State(ctx): State<Ctx>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult<Response> {
    let id = item_id(&id);
    known(&ctx, &id)?;
    let repository = body["repository"].as_str().unwrap_or_default();
    let base =
        body["base"].as_str().map(str::trim).filter(|base| !base.is_empty()).ok_or_else(|| {
            ApiError::bad(said("Say the base branch.", "Indica la rama base.", "Diga a branch base."))
        })?;
    let from = body["from"].as_str().map(str::trim).filter(|from| !from.is_empty());
    ctx.backend.orchestrator.choose_base(&id, repository, base, from).await?;
    Ok(done())
}

pub async fn cancel(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<Response> {
    let id = item_id(&id);
    known(&ctx, &id)?;
    ctx.backend.orchestrator.cancel(&id)?;
    Ok(done())
}

pub async fn step(
    State(ctx): State<Ctx>,
    Path((id, step)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let id = item_id(&id);
    let item =
        ctx.backend.orchestrator.item(&id)?.ok_or_else(|| {
            ApiError::missing(said("There is no such item.", "No existe ese ítem.", "Não há esse item."))
        })?;
    let attempt = query.get("attempt").and_then(|text| text.parse::<u32>().ok());
    let view = ctx.backend.orchestrator.step_view(&id, &step, attempt).await?;
    let latest = view.attempts.last().map_or(0, |last| last.n);
    let run = item.steps.iter().rev().find(|run| run.id == step);
    let waiting = view.attempt == latest && run.is_some_and(|run| run.state == StepState::WaitingHuman);
    let connections = ctx.backend.store.connections()?;
    let language = item.input["language"].as_str().and_then(domain::Language::named).unwrap_or(ctx.language());
    let place = Place { connections: &connections, waiting, language };
    let attempts: Vec<Value> = view
        .attempts
        .iter()
        .map(|attempt| {
            json!({
                "n": attempt.n, "state": item_view::state(attempt.state),
                "startedAt": iso(attempt.started_at), "endedAt": attempt.ended_at.map(iso),
            })
        })
        .collect();
    let mut asked = view.asked;
    let mut blocks = blocks::normalized(&place, &view.blocks);
    let stuck = item.steps.iter().any(|run| run.id.is_empty() && run.state == StepState::WaitingHuman);
    if stuck && run.is_some_and(|run| run.state == StepState::Failed) {
        let decided = ctx.backend.orchestrator.step_view(&id, "", None).await?;
        let place = Place { connections: &connections, waiting: true, language };
        blocks.extend(blocks::normalized(&place, &decided.blocks));
        asked = asked.or(decided.asked);
    }
    Ok(reply(json!({
        "item": id.as_str(), "step": step, "attempt": view.attempt, "attempts": attempts, "blocks": blocks,
        "asked": asked,
    })))
}
