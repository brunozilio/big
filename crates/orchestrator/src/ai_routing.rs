use std::path::{Path, PathBuf};

use domain::Language;
use domain::principal::{Principal, UserId};
use domain::routing_rules::{
    self, Choice, Facts, FieldSpec, Known, RoutingBook, Run, Upgrade, ValuesFrom, read_fields, reading,
};
use domain::tenancy::Owner;
use domain::workflow::{ItemId, WorkItem};
use serde_json::{Map, Value, json};
use brand::directory::{MOST_PAGE, PAGE};
use store::Store;
use store::directory_pages::{GroupsIn, Page, PeopleIn, Search, limit_of};
use store::groups::Group;
use store::ownership::APPLICATION;

pub const FILE: &str = content::declarations::ROUTING_FIELDS;
const EXPORT: &str = "fields";

pub const PERSON_ID: &str = "person.id";
pub const PERSON_GROUPS: &str = "person.groups";
pub const ROLE: &str = "role";
pub const PURPOSE: &str = "purpose";
const PEOPLE: &str = "people";
const GROUPS: &str = "groups";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub label: String,
    pub values: Vec<Choice>,
}

#[derive(Debug)]
pub struct Catalog<'a> {
    pub store: &'a Store,
    pub data: &'a Path,
    pub workflows: Vec<String>,
    pub language: Language,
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

pub fn purpose_fields(fields: &[FieldSpec]) -> Vec<String> {
    reading(fields, PURPOSE)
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
        group: target(fields, PERSON_GROUPS, fallback.group),
        role: target(fields, ROLE, fallback.role),
        former,
    }
}

pub fn book(store: &Store, former: Vec<(String, String)>) -> store::Result<RoutingBook> {
    let fields = declared();
    Ok(settled(store.ai_routing(&upgrade(&fields, former))?, &role_fields(&fields)))
}

pub fn tiers_settled(book: RoutingBook) -> RoutingBook {
    settled(book, &role_fields(&declared()))
}

fn settled(mut book: RoutingBook, roles: &[String]) -> RoutingBook {
    let tiers = agent_engine::tiers::current();
    for condition in book.rules.iter_mut().flat_map(|rule| &mut rule.when) {
        if !roles.contains(&condition.field) {
            continue;
        }
        let mut kept: Vec<String> = Vec::new();
        for value in std::mem::take(&mut condition.values) {
            let name = tiers.find(&value).map_or(value, |spec| spec.name.clone());
            if !kept.contains(&name) {
                kept.push(name);
            }
        }
        condition.values = kept;
    }
    book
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

fn person_item(catalog: &Catalog<'_>, principal: &Principal) -> Value {
    let label = [principal.name.trim(), principal.email.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| unnamed(catalog.language, principal.user.is_local()))
        .to_owned();
    json!({ "id": principal.user.as_str(), "label": label, "email": principal.email })
}

fn group_item(group: &Group) -> Value {
    json!({ "id": group.id, "label": group.name })
}

fn mapped<T>(page: Page<T>, shown: impl Fn(&T) -> Value) -> Page<Value> {
    Page { items: page.items.iter().map(shown).collect(), next: page.next }
}

fn searched(catalog: &Catalog<'_>, path: &str, search: &Search) -> store::Result<Option<Page<Value>>> {
    Ok(match path {
        PEOPLE => {
            let page = catalog.store.people_page(PeopleIn::Directory, search)?;
            Some(mapped(page, |entry| person_item(catalog, &entry.principal)))
        }
        GROUPS => Some(mapped(catalog.store.groups_page(GroupsIn::Directory, search)?, group_item)),
        _ => None,
    })
}

fn named(catalog: &Catalog<'_>, path: &str, value: &str) -> store::Result<Vec<Value>> {
    let direct = match path {
        PEOPLE => {
            let by_id = catalog.store.user(&UserId(value.to_owned()))?;
            let by_email = catalog.store.user_by_email(value)?;
            by_id.into_iter().chain(by_email).map(|person| person_item(catalog, &person)).collect()
        }
        _ => catalog.store.group(value)?.iter().map(group_item).collect::<Vec<_>>(),
    };
    let search = Search { text: value.to_owned(), after: None, limit: limit_of(Some(usize::MAX), PAGE.get(), MOST_PAGE.get()) };
    let found = searched(catalog, path, &search)?.map(|page| page.items).unwrap_or_default();
    Ok(direct.into_iter().chain(found).collect())
}

fn first(catalog: &Catalog<'_>, path: &str) -> store::Result<Value> {
    let search = Search { limit: limit_of(None, PAGE.get(), MOST_PAGE.get()), ..Search::default() };
    Ok(Value::Array(searched(catalog, path, &search)?.map(|page| page.items).unwrap_or_default()))
}

fn paged_path(field: &FieldSpec) -> Option<&str> {
    match &field.values {
        ValuesFrom::Catalog { path, .. } if [PEOPLE, GROUPS].contains(&path.as_str()) => Some(path),
        _ => None,
    }
}

fn choices_of(catalog: &Catalog<'_>, field: &FieldSpec, path: &str, items: Vec<Value>) -> Vec<Choice> {
    routing_rules::choices(&json!({ path: items }), field, catalog.language)
}

pub fn searchable(field: &FieldSpec) -> bool {
    paged_path(field).is_some()
}

pub fn values_page(catalog: &Catalog<'_>, field: &FieldSpec, search: &Search) -> store::Result<Option<Page<Choice>>> {
    let Some(path) = paged_path(field) else { return Ok(None) };
    let page = searched(catalog, path, search)?;
    Ok(page.map(|page| Page { items: choices_of(catalog, field, path, page.items), next: page.next }))
}

pub fn chosen(catalog: &Catalog<'_>, field: &FieldSpec, book: &RoutingBook) -> store::Result<Vec<Choice>> {
    let Some(path) = paged_path(field) else { return Ok(Vec::new()) };
    let mut kept: Vec<Choice> = Vec::new();
    let conditions = book.rules.iter().flat_map(|rule| &rule.when).filter(|condition| condition.field == field.key);
    for value in conditions.flat_map(|condition| &condition.values) {
        if kept.iter().any(|choice| choice.id == *value) {
            continue;
        }
        let items = named(catalog, path, value)?;
        kept.extend(choices_of(catalog, field, path, items).into_iter().find(|choice| choice.id == *value));
    }
    Ok(kept)
}

fn tiers(language: Language) -> Value {
    let tiers = agent_engine::tiers::current();
    listing(tiers.all().iter().map(|tier| (tier.name.clone(), tier.label_in(language))))
}

fn purposes(language: Language) -> Value {
    let features = domain::model_roles::FEATURES.iter();
    listing(features.map(|spec| (spec.name.to_owned(), spec.label_in(language).to_owned())))
}

fn providers() -> Value {
    listing(agent_engine::providers::all().into_iter().map(|provider| {
        let name = agent_engine::providers::name(domain::ModelProvider::named(provider.id()));
        (provider.id().to_owned(), name)
    }))
}

fn project_folders(catalog: &Catalog<'_>, applications: &[store::Application]) -> store::Result<Vec<PathBuf>> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for application in applications {
        let owner = catalog.store.owner_of(store::ownership::APPLICATION, &application.id)?;
        for repository in &application.repositories {
            let folder = PathBuf::from(repository.directory.trim());
            let allowed = || crate::area::allowed(catalog.data, &owner, &folder);
            if folder.is_dir() && !folders.contains(&folder) && allowed() {
                folders.push(folder);
            }
        }
    }
    Ok(folders)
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
        "people": first(catalog, PEOPLE)?,
        "groups": first(catalog, GROUPS)?,
        "tiers": tiers(catalog.language),
        "purposes": purposes(catalog.language),
        "applications": listing(applications.iter().map(|found| (found.id.clone(), found.name.clone()))),
        "workflows": listing(catalog.workflows.iter().map(|name| (name.clone(), name.clone()))),
        "providers": providers(),
        "agents": agents_in(&project_folders(catalog, &applications)?),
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

pub fn known(catalog: &Catalog<'_>, accounts: Vec<String>, book: &RoutingBook) -> store::Result<Known> {
    let declared = declared();
    let mut known = known_by(catalog, accounts, &declared)?;
    for field in &declared {
        let used = chosen(catalog, field, book)?;
        if let Some((_, values)) = known.fields.iter_mut().find(|(key, _)| *key == field.key) {
            values.extend(used.into_iter().map(|choice| choice.id));
        }
    }
    Ok(known)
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
    let groups: Vec<String> =
        store.memberships_of(&user).unwrap_or_default().into_iter().map(|membership| membership.group).collect();
    let mut shown = json!({ "id": owner, "groups": groups });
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
    let group = store.recorded_owner(APPLICATION, &id).ok().flatten().and_then(|owner| match Owner::parse(&owner) {
        Some(Owner::Group(group)) => Some(group),
        _ => None,
    });
    if let Some(group) = group {
        shown.insert("group".into(), json!(group));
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
        Some((_, Some(Owner::Group(group)))) => put(&mut document, "group", Some(&group)),
        _ => {}
    }
    let tiers = agent_engine::tiers::current();
    let role = run.role.map(|role| tiers.find(role).map_or(role, |spec| spec.name.as_str()));
    put(&mut document, ROLE, role);
    put(&mut document, PURPOSE, run.purpose);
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
