use std::path::Path;

use domain::Language;
use domain::principal::UserId;
use domain::routing_rules::{FieldSpec, Facts, Known, ROLE, Run, ValuesFrom, read_fields};
use domain::tenancy::Owner;
use domain::workflow::{ItemId, WorkItem};
use serde_json::Value;
use store::Store;
use store::ownership::APPLICATION;

pub const FILE: &str = "routing-fields.ts";
const EXPORT: &str = "fields";

pub const PERSON: &str = "person";
pub const TEAMS: &str = "teams";
pub const APPLICATION_FACT: &str = "application";
pub const WORKFLOW: &str = "workflow";
pub const PROVIDER: &str = "provider";
pub const AGENT: &str = "agent";
pub const FACTS: &[&str] = &[PERSON, TEAMS, ROLE, APPLICATION_FACT, WORKFLOW, PROVIDER, AGENT];
pub const INPUT_PATH: &str = "input.";
pub const APPLICATION_PATH: &str = "application.";
pub const LISTS: &[&str] = &["people", "teams", "tiers", "applications", "workflows", "providers", "agents"];

#[derive(Debug)]
struct Seen<'a> {
    store: &'a Store,
    run: Run<'a>,
    item: Option<WorkItem>,
    owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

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

pub fn reading(fields: &[FieldSpec], fact: &str) -> Vec<String> {
    fields.iter().filter(|field| field.fact == fact).map(|field| field.key.clone()).collect()
}

fn own(value: Option<&str>) -> Vec<String> {
    value.map(str::to_owned).into_iter().collect()
}

fn choice(id: impl Into<String>, label: impl Into<String>) -> Choice {
    Choice { id: id.into(), label: label.into() }
}

fn people(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(catalog
        .store
        .people(catalog.now)?
        .into_iter()
        .map(|person| {
            let principal = person.principal;
            let name = if principal.name.trim().is_empty() { principal.email.clone() } else { principal.name };
            choice(principal.user.as_str(), name)
        })
        .collect())
}

fn tiers(language: Language) -> Vec<Choice> {
    let tiers = agent_engine::tiers::current();
    tiers.all().iter().map(|tier| choice(tier.name.clone(), tier.label_in(language))).collect()
}

fn providers() -> Vec<Choice> {
    agent_engine::providers::all()
        .into_iter()
        .map(|provider| {
            choice(provider.id(), agent_engine::providers::name(domain::ModelProvider::named(provider.id())))
        })
        .collect()
}

fn agents() -> Vec<Choice> {
    let mut found: Vec<Choice> = Vec::new();
    for agent in agent_engine::tools::builtin_agents::all() {
        if !found.iter().any(|known| known.id == agent.name) {
            found.push(choice(agent.name.clone(), agent.name));
        }
    }
    found
}

fn list(catalog: &Catalog<'_>, name: &str) -> store::Result<Vec<Choice>> {
    Ok(match name {
        "people" => people(catalog)?,
        "teams" => catalog.store.team_names()?.into_iter().map(|(id, name)| choice(id, name)).collect(),
        "tiers" => tiers(catalog.language),
        "applications" => catalog.store.applications()?.into_iter().map(|found| choice(found.id, found.name)).collect(),
        "workflows" => catalog.workflows.iter().map(|name| choice(name.clone(), name.clone())).collect(),
        "providers" => providers(),
        "agents" => agents(),
        unknown => {
            tracing::warn!(list = unknown, "a routing field names a list the platform does not offer");
            Vec::new()
        }
    })
}

pub fn values(catalog: &Catalog<'_>, field: &FieldSpec) -> store::Result<Vec<Choice>> {
    match &field.values {
        ValuesFrom::List(name) => list(catalog, name),
        ValuesFrom::Fixed(fixed) => {
            Ok(fixed.iter().map(|value| choice(value.id.clone(), value.label.or(catalog.language, &value.id))).collect())
        }
    }
}

pub fn listed(catalog: &Catalog<'_>, fields: &[FieldSpec]) -> store::Result<Vec<Listed>> {
    fields
        .iter()
        .map(|field| {
            Ok(Listed { key: field.key.clone(), label: field.label(catalog.language), values: values(catalog, field)? })
        })
        .collect()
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

fn person_fact(seen: &Seen<'_>) -> Vec<String> {
    let owner = seen.owner.as_deref();
    owner.filter(|owner| Owner::parse(owner).is_none()).map(str::to_owned).into_iter().collect()
}

fn application_id(seen: &Seen<'_>) -> Option<String> {
    crate::application::id_of(&seen.item.as_ref()?.input)
}

fn team_of_application(seen: &Seen<'_>) -> Option<String> {
    let owner = seen.store.recorded_owner(APPLICATION, &application_id(seen)?).ok().flatten()?;
    match Owner::parse(&owner) {
        Some(Owner::Team(team)) => Some(team),
        _ => None,
    }
}

fn team_facts(seen: &Seen<'_>) -> Vec<String> {
    let mut teams: Vec<String> = team_of_application(seen).into_iter().collect();
    let owned = match seen.owner.as_deref().map(|owner| (owner, Owner::parse(owner))) {
        Some((_, Some(Owner::Team(team)))) => vec![team],
        Some((person, None)) => {
            let memberships = seen.store.memberships_of(&UserId(person.to_owned())).unwrap_or_default();
            memberships.into_iter().map(|membership| membership.team).collect()
        }
        _ => Vec::new(),
    };
    for team in owned {
        if !teams.contains(&team) {
            teams.push(team);
        }
    }
    teams
}

fn scalars(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Number(number) => vec![number.to_string()],
        Value::Bool(flag) => vec![flag.to_string()],
        Value::Array(listed) => listed.iter().filter(|value| !value.is_array()).flat_map(scalars).collect(),
        Value::Null | Value::Object(_) => Vec::new(),
    }
}

fn at(value: &Value, path: &str) -> Vec<String> {
    let found = path.split('.').try_fold(value, |current, step| match current {
        Value::Array(listed) => step.parse::<usize>().ok().and_then(|index| listed.get(index)),
        _ => current.get(step),
    });
    found.map(scalars).unwrap_or_default()
}

fn application_at(seen: &Seen<'_>, path: &str) -> Vec<String> {
    let stored = application_id(seen).and_then(|id| seen.store.application(&id).ok().flatten());
    let shown = stored.and_then(|application| serde_json::to_value(application).ok());
    shown.map(|shown| at(&shown, path)).unwrap_or_default()
}

fn fact(seen: &Seen<'_>, name: &str) -> Vec<String> {
    match name {
        PERSON => person_fact(seen),
        TEAMS => team_facts(seen),
        ROLE => own(seen.run.role),
        APPLICATION_FACT => application_id(seen).into_iter().collect(),
        WORKFLOW => seen.item.as_ref().map(|item| item.workflow.clone()).into_iter().collect(),
        PROVIDER => own(seen.run.provider),
        AGENT => own(seen.run.agent),
        path => {
            if let Some(inside) = path.strip_prefix(INPUT_PATH) {
                seen.item.as_ref().map(|item| at(&item.input, inside)).unwrap_or_default()
            } else if let Some(inside) = path.strip_prefix(APPLICATION_PATH) {
                application_at(seen, inside)
            } else {
                Vec::new()
            }
        }
    }
}

pub fn facts(store: &Store, run: Run<'_>) -> Facts {
    facts_by(store, run, &declared())
}

pub fn facts_by(store: &Store, run: Run<'_>, fields: &[FieldSpec]) -> Facts {
    let item = run.item.and_then(|item| store.item(&ItemId::from(item)).ok().flatten());
    let owner = match &item {
        Some(item) => Some(crate::owners::of(store, item)),
        None => run.owner.map(str::to_owned),
    };
    let seen = Seen { store, run, item, owner: owner.and_then(|owner| held(store, &owner)) };
    let mut facts = Facts::default();
    for field in fields {
        facts.set(&field.key, fact(&seen, &field.fact));
    }
    facts
}

pub fn known(catalog: &Catalog<'_>, accounts: Vec<String>) -> store::Result<Known> {
    known_by(catalog, accounts, &declared())
}

pub fn known_by(catalog: &Catalog<'_>, accounts: Vec<String>, fields: &[FieldSpec]) -> store::Result<Known> {
    let fields = fields
        .iter()
        .map(|field| Ok((field.key.clone(), values(catalog, field)?.into_iter().map(|choice| choice.id).collect())))
        .collect::<store::Result<_>>()?;
    Ok(Known { accounts, fields })
}

#[cfg(test)]
#[path = "ai_routing_tests.rs"]
mod tests;
