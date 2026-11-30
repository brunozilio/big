use std::path::{Path, PathBuf};

use domain::Language;
use domain::principal::UserId;
use domain::routing_rules::{self, Choice, Facts, FieldSpec, Known, RoutingBook, Run, Upgrade, read_fields, reading};
use domain::tenancy::Owner;
use domain::workflow::{ItemId, WorkItem};
use serde_json::{Map, Value, json};
use store::Store;
use store::ownership::APPLICATION;

pub const FILE: &str = "routing-fields.ts";
const EXPORT: &str = "fields";

pub const PERSON_ID: &str = "person.id";
pub const PERSON_TEAMS: &str = "person.teams";
pub const ROLE: &str = "role";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub label: String,
    pub values: Vec<Choice>,
}

#[derive(Debug)]
pub struct Catalog<'a> {
    pub store: &'a Store,
    pub workflows: Vec<String>,
    pub language: Language,
    pub now: i64,
}

pub fn declared() -> Vec<FieldSpec> {
    read_fields(&content::value(FILE, EXPORT).unwrap_or_default())
}

pub fn declared_in(folder: Option<&Path>) -> Vec<FieldSpec> {
    read_fields(&content::value_in(folder, FILE, EXPORT).unwrap_or_default())
}

pub fn role_fields(fields: &[FieldSpec]) -> Vec<String> {
    reading(fields, ROLE)
}

fn target(fields: &[FieldSpec], path: &str, fallback: String) -> String {
    match reading(fields, path).into_iter().next() {
        Some(key) => key,
        None => {
            tracing::warn!(path, kept = %fallback, "no routing field reads this part of the run; old rules keep the condition under its old name");
            fallback
        }
    }
}

pub fn upgrade(fields: &[FieldSpec], former: Vec<(String, String)>) -> Upgrade {
    let fallback = Upgrade::default();
    Upgrade {
        person: target(fields, PERSON_ID, fallback.person),
        team: target(fields, PERSON_TEAMS, fallback.team),
        role: target(fields, ROLE, fallback.role),
        former,
    }
}

pub fn book(store: &Store, former: Vec<(String, String)>) -> store::Result<RoutingBook> {
    store.ai_routing(&upgrade(&declared(), former))
}

fn listing(items: impl IntoIterator<Item = (String, String)>) -> Value {
    Value::Array(items.into_iter().map(|(id, label)| json!({ "id": id, "label": label })).collect())
}

fn unnamed(language: Language, local: bool) -> &'static str {
    match (language, local) {
        (Language::English, true) => "You",
        (Language::Spanish, true) => "Tú",
        (Language::Portuguese, true) => "Você",
        (Language::English, false) => "No name",
        (Language::Spanish, false) => "Sin nombre",
        (Language::Portuguese, false) => "Sem nome",
    }
}

fn people(catalog: &Catalog<'_>) -> store::Result<Value> {
    let people = catalog.store.people(catalog.now)?;
    Ok(Value::Array(
        people
            .into_iter()
            .map(|person| {
                let principal = person.principal;
                let label = [principal.name.trim(), principal.email.trim()]
                    .into_iter()
                    .find(|text| !text.is_empty())
                    .unwrap_or_else(|| unnamed(catalog.language, principal.user.is_local()))
                    .to_owned();
                json!({ "id": principal.user.as_str(), "label": label, "email": principal.email })
            })
            .collect(),
    ))
}

fn areas(store: &Store) -> store::Result<Value> {
    let directory = store.directory()?;
    Ok(listing(directory.areas.iter().map(|area| (area.id.clone(), directory.path(&area.id)))))
}

fn tiers(language: Language) -> Value {
    let tiers = agent_engine::tiers::current();
    listing(tiers.all().iter().map(|tier| (tier.name.clone(), tier.label_in(language))))
}

fn providers() -> Value {
    listing(agent_engine::providers::all().into_iter().map(|provider| {
        let name = agent_engine::providers::name(domain::ModelProvider::named(provider.id()));
        (provider.id().to_owned(), name)
    }))
}

fn project_folders(applications: &[store::Application]) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for repository in applications.iter().flat_map(|application| &application.repositories) {
        let folder = PathBuf::from(repository.directory.trim());
        if folder.is_dir() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

pub fn agents_in(folders: &[PathBuf]) -> Value {
    let mut found: Vec<(String, String)> = Vec::new();
    let project = folders.iter().flat_map(|folder| {
        agent_engine::tools::subagent::discover(domain::Folder { cwd: folder, extensions: None }, None)
    });
    for agent in project.chain(agent_engine::tools::builtin_agents::all()) {
        if !found.iter().any(|(known, _)| *known == agent.name) {
            found.push((agent.name.clone(), agent.name));
        }
    }
    listing(found)
}

pub fn catalog_document(catalog: &Catalog<'_>) -> store::Result<Value> {
    let applications = catalog.store.applications()?;
    Ok(json!({
        "people": people(catalog)?,
        "teams": areas(catalog.store)?,
        "tiers": tiers(catalog.language),
        "applications": listing(applications.iter().map(|found| (found.id.clone(), found.name.clone()))),
        "workflows": listing(catalog.workflows.iter().map(|name| (name.clone(), name.clone()))),
        "providers": providers(),
        "agents": agents_in(&project_folders(&applications)),
    }))
}

pub fn listed(catalog: &Catalog<'_>, fields: &[FieldSpec]) -> store::Result<Vec<Listed>> {
    let document = catalog_document(catalog)?;
    Ok(fields
        .iter()
        .map(|field| Listed {
            key: field.key.clone(),
            label: field.label(catalog.language),
            values: routing_rules::choices(&document, field, catalog.language),
        })
        .collect())
}

pub fn known(catalog: &Catalog<'_>, accounts: Vec<String>) -> store::Result<Known> {
    known_by(catalog, accounts, &declared())
}

pub fn known_by(catalog: &Catalog<'_>, accounts: Vec<String>, fields: &[FieldSpec]) -> store::Result<Known> {
    let fields = listed(catalog, fields)?
        .into_iter()
        .map(|field| (field.key, field.values.into_iter().map(|choice| choice.id).collect()))
        .collect();
    Ok(Known { accounts, fields })
}

fn held(store: &Store, owner: &str) -> Option<String> {
    match Owner::parse(owner) {
        Some(Owner::Service(_)) => match store.service_owner(owner) {
            Ok(Some(found)) if found != owner => held(store, &found),
            _ => None,
        },
        _ => Some(owner.to_owned()),
    }
}

fn person(store: &Store, owner: &str) -> Value {
    let user = UserId(owner.to_owned());
    let teams: Vec<String> =
        store.memberships_of(&user).unwrap_or_default().into_iter().map(|membership| membership.team).collect();
    let mut shown = json!({ "id": owner, "teams": teams });
    if let Ok(Some(principal)) = store.user(&user) {
        shown["name"] = json!(principal.name);
        shown["email"] = json!(principal.email);
    }
    shown
}

fn application(store: &Store, item: &WorkItem) -> Option<Value> {
    let id = crate::application::id_of(&item.input)?;
    let stored = store.application(&id).ok().flatten().and_then(|found| serde_json::to_value(found).ok());
    let mut shown = match stored {
        Some(Value::Object(fields)) => fields,
        _ => Map::new(),
    };
    shown.insert("id".into(), json!(id));
    let team = store.recorded_owner(APPLICATION, &id).ok().flatten().and_then(|owner| match Owner::parse(&owner) {
        Some(Owner::Team(team)) => Some(team),
        _ => None,
    });
    if let Some(team) = team {
        shown.insert("team".into(), json!(team));
    }
    Some(Value::Object(shown))
}

fn put(document: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        document.insert(key.to_owned(), json!(value));
    }
}

pub fn document(store: &Store, run: Run<'_>) -> Value {
    let item = run.item.and_then(|item| store.item(&ItemId::from(item)).ok().flatten());
    let owner = match &item {
        Some(item) => Some(crate::owners::of(store, item)),
        None => run.owner.map(str::to_owned),
    };
    let owner = owner.and_then(|owner| held(store, &owner));
    let mut document = Map::new();
    put(&mut document, "owner", owner.as_deref());
    match owner.as_deref().map(|owner| (owner, Owner::parse(owner))) {
        Some((person_id, None)) => {
            document.insert("person".into(), person(store, person_id));
        }
        Some((_, Some(Owner::Team(team)))) => put(&mut document, "team", Some(&team)),
        _ => {}
    }
    put(&mut document, ROLE, run.role);
    put(&mut document, "provider", run.provider);
    put(&mut document, "agent", run.agent);
    if let Some(item) = &item {
        put(&mut document, "item", Some(item.id.as_str()));
        put(&mut document, "workflow", Some(&item.workflow));
        document.insert("input".into(), item.input.clone());
        if let Some(found) = application(store, item) {
            document.insert("application".into(), found);
        }
    }
    Value::Object(document)
}

pub fn facts(store: &Store, run: Run<'_>) -> Facts {
    facts_by(store, run, &declared())
}

pub fn facts_by(store: &Store, run: Run<'_>, fields: &[FieldSpec]) -> Facts {
    routing_rules::facts_of(&document(store, run), fields)
}

#[cfg(test)]
#[path = "ai_routing_tests.rs"]
mod tests;
