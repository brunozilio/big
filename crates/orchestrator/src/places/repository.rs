use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use domain::Language;
use domain::effect::ErrorClass;
use domain::workflow::WorkItem;
use serde_json::Value;
use store::ownership::APPLICATION;
use store::{KeptRepository, RepositorySource};
use workspaces::Problem;

use super::names;
use crate::agent::{Failure, blocking};
use crate::area;
use crate::repos::Checkout;
use crate::shared::Shared;

pub const CREDENTIALS_PATH: &str = "/api/git/credentials";
const LENT_HOURS: i64 = 24;
pub use platform::git::HELPER_COMMAND;
const NOT_CLONED_AGAIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub folder: PathBuf,
    pub kept: KeptRepository,
}

impl Ready {
    pub fn alone(&self) -> bool {
        self.kept.remote.is_none()
    }
}

pub fn retry(why: String) -> Failure {
    Failure::Class(ErrorClass::Transient, why)
}

pub fn owner(shared: &Shared, input: &Value) -> String {
    let application = crate::application::id_of(input);
    let recorded = application.and_then(|id| shared.store.recorded_owner(APPLICATION, &id).ok().flatten());
    recorded.unwrap_or_else(|| domain::principal::owner_in(input).to_owned())
}

pub fn name_of(checkout: &Checkout, owner: &str) -> Option<String> {
    if checkout.id.is_empty() {
        return None;
    }
    let own = names::workspace(owner, &checkout.id);
    let kept = checkout.directory.as_deref().and_then(|directory| names::clone_of(directory, &checkout.id));
    Some(kept.filter(|kept| !area::enforced() || *kept == own).unwrap_or(own))
}

pub fn located(shared: &Shared, input: &Value, checkouts: Vec<Checkout>) -> Vec<Checkout> {
    if shared.config.servers.is_none() && !area::enforced() {
        return checkouts;
    }
    let owner = owner(shared, input);
    checkouts
        .into_iter()
        .map(|checkout| {
            let mut checkout = area::kept_inside(&shared.config.data, &owner, checkout);
            if shared.config.servers.is_none() {
                return checkout;
            }
            let missing = checkout.directory.as_deref().is_none_or(|directory| !directory.is_dir());
            if let Some(name) = name_of(&checkout, &owner).filter(|_| missing) {
                checkout.directory = Some(names::path(&shared.config.data, &name));
            }
            checkout
        })
        .collect()
}

fn declared_remote(checkout: &Checkout) -> Option<(String, String)> {
    let declared = crate::kinds::fields(Language::English);
    let field = declared.into_iter().find(|field| field.kind == crate::kinds::REMOTE)?;
    let remote = checkout.text(&field.key);
    Some((remote, field.suggests))
}

fn remote_of(shared: &Shared, owner: &str, checkout: &Checkout) -> Option<String> {
    let declared = declared_remote(checkout).map(|(remote, _)| remote).filter(|remote| !remote.is_empty());
    declared.or_else(|| {
        let source = shared.store.repository_source(owner, &checkout.id).ok().flatten()?;
        Some(source.remote).filter(|remote| !remote.is_empty())
    })
}

fn lending(shared: &Shared, owner: &str, input: &Value, id: &str) -> Option<String> {
    let application = crate::application::id_of(input).and_then(|id| shared.store.application(&id).ok().flatten());
    let declared = crate::kinds::fields(Language::English);
    let capability = declared.into_iter().find(|field| field.kind == crate::kinds::REMOTE)?.suggests;
    if capability.is_empty() {
        return None;
    }
    let repository = application.as_ref().and_then(|found| found.repositories.iter().find(|known| known.id == id));
    let bound = repository
        .and_then(|known| known.bound(&capability))
        .or_else(|| application.as_ref().and_then(|found| found.bound(&capability)));
    let theirs = shared.store.connections_of(owner).ok()?;
    if let Some(bound) = bound {
        return theirs.into_iter().find(|record| record.id == bound.connection).map(|found| found.id);
    }
    theirs.into_iter().find(|record| record.capabilities.contains(&capability)).map(|found| found.id)
}

type Lender = (String, String);

static LENT: Mutex<BTreeMap<Lender, String>> = Mutex::new(BTreeMap::new());

pub fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

pub fn lasting() -> i64 {
    let hours = brand::workspaces::CREDENTIAL_HOURS.trim().parse::<i64>().ok().filter(|hours| *hours > 0);
    hours.unwrap_or(LENT_HOURS).saturating_mul(3600)
}

pub fn helper(store: &store::Store, server: &str, owner: &str, connection: &str) -> store::Result<String> {
    let lender = (owner.to_owned(), connection.to_owned());
    let mut lent = LENT.lock().unwrap_or_else(PoisonError::into_inner);
    let now = now();
    let until = now.saturating_add(lasting());
    if let Some(token) = lent.get(&lender)
        && store.loan(token, now)? == Some(lender.clone())
        && store.renew_loan(token, until, now)?
    {
        return Ok(workspaces::loan(server, token));
    }
    let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    store.put_loan(&token, store::Lent { owner, connection, expires: until }, now)?;
    let loan = workspaces::loan(server, &token);
    lent.insert(lender, token);
    Ok(loan)
}

pub fn credentials(shared: &Shared, owner: &str, input: &Value, id: &str) -> String {
    let Some(server) = shared.config.server.as_deref() else { return String::new() };
    let Some(connection) = lending(shared, owner, input, id) else { return String::new() };
    helper(&shared.store, server, owner, &connection).unwrap_or_else(|error| {
        tracing::warn!(%error, "the account that lends the repository's credentials could not be read");
        String::new()
    })
}

pub fn checked(remote: &str) -> Result<(), String> {
    workspaces::checked(remote).map_err(|problem| problem.to_string())
}

pub fn clone(remote: &str, folder: &Path, helper: &str, owner: &str) -> Result<(), String> {
    let settings = super::Settings::from_config();
    let clone = workspaces::Clone { remote, folder, owner, helper, partial: false, within: settings.clone };
    let made = workspaces::cloned(&clone).map_err(|problem| problem.to_string())?;
    if !made {
        workspaces::lend(folder, helper).map_err(|problem| problem.to_string())?;
    }
    Ok(())
}

fn record(shared: &Shared, (owner, id): (&str, &str), folder: &Path) -> Option<String> {
    let remote = crate::git::origin(folder).map(|url| workspaces::without_secrets(&url));
    let source = RepositorySource {
        owner: owner.to_owned(),
        id: id.to_owned(),
        remote: remote.clone().unwrap_or_default(),
        resources: folder.join(brand::DIR).is_dir(),
    };
    if let Err(error) = shared.store.keep_repository_source(&source) {
        tracing::warn!(%error, "where a repository comes from could not be recorded");
    }
    remote
}

pub fn unobtained(shared: &Shared, input: &Value, name: &str, why: &str) -> String {
    crate::texts::repository_missing(crate::agent::language_of(shared, input), name, why)
}

fn failed(shared: &Shared, input: &Value, name: &str, problem: &Problem) -> Failure {
    let text = unobtained(shared, input, name, &problem.to_string());
    if problem.lasting() { Failure::Blocked(text) } else { retry(text) }
}

fn wrong(folder: &Path, remote: Option<&str>) -> bool {
    let known = crate::git::origin(folder);
    match (known, remote) {
        (Some(known), Some(remote)) => !workspaces::same(&known, remote),
        _ => false,
    }
}

struct Asked {
    checkout: Checkout,
    input: Value,
    owner: String,
    name: String,
    folder: PathBuf,
}

fn cloned(shared: &Shared, asked: &Asked, remote: &str) -> Result<(), Failure> {
    let helper = credentials(shared, &asked.owner, &asked.input, &asked.checkout.id);
    let key = asked.folder.clone();
    {
        let refused = shared.places.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, why)) = refused.get(&key)
            && at.elapsed() < NOT_CLONED_AGAIN
        {
            return Err(retry(why.clone()));
        }
    }
    let clone = workspaces::Clone {
        remote,
        folder: &asked.folder,
        owner: &asked.owner,
        helper: &helper,
        partial: shared.config.places.partial,
        within: shared.config.places.clone,
    };
    match workspaces::cloned(&clone) {
        Ok(made) => {
            if !made && let Err(error) = workspaces::lend(&asked.folder, &helper) {
                tracing::warn!(%error, "the credentials of a clone could not be renewed");
            }
            shared.places.refused.lock().unwrap_or_else(PoisonError::into_inner).remove(&key);
            Ok(())
        }
        Err(problem) => {
            let failure = failed(shared, &asked.input, &asked.checkout.name, &problem);
            if let Failure::Class(_, why) = &failure {
                let told = (std::time::Instant::now(), why.clone());
                shared.places.refused.lock().unwrap_or_else(PoisonError::into_inner).insert(key, told);
            }
            Err(failure)
        }
    }
}

fn obtained(shared: &Arc<Shared>, asked: &mut Asked) -> Result<Ready, Failure> {
    let data = &shared.config.data;
    let managed = names::path(data, &asked.name);
    let declared = remote_of(shared, &asked.owner, &asked.checkout);
    let standing = workspaces::is_repository(&asked.folder) && !wrong(&asked.folder, declared.as_deref());
    if !standing {
        asked.folder.clone_from(&managed);
    }
    let in_place = asked.checkout.in_place && asked.folder.is_dir();
    if !workspaces::is_repository(&asked.folder) && !in_place {
        let saved = shared.store.work_place(&asked.name).map_err(|error| retry(error.to_string()))?;
        let saved = saved.filter(|row| row.work.object.is_some());
        match (declared.as_deref(), saved) {
            (_, Some(_)) => super::bring_now(shared, &asked.name, &asked.owner)?,
            (Some(remote), None) => cloned(shared, asked, remote)?,
            (None, None) => {
                let why = crate::texts::no_remote(crate::agent::language_of(shared, &asked.input));
                return Err(retry(unobtained(shared, &asked.input, &asked.checkout.name, why)));
            }
        }
        shared.forget_scripts();
    } else if asked.folder == managed {
        let helper = credentials(shared, &asked.owner, &asked.input, &asked.checkout.id);
        if let Err(error) = workspaces::lend(&asked.folder, &helper) {
            tracing::warn!(%error, "the credentials of a clone could not be renewed");
        }
    }
    let remote = record(shared, (&asked.owner, &asked.checkout.id), &asked.folder);
    let kept = KeptRepository {
        id: asked.checkout.id.clone(),
        owner: asked.owner.clone(),
        place: Some(asked.name.clone()),
        remote,
        name: asked.checkout.name.clone(),
        branch: None,
    };
    Ok(Ready { folder: asked.folder.clone(), kept })
}

fn asked(shared: &Shared, input: &Value, checkout: &Checkout) -> Option<Asked> {
    let owner = owner(shared, input);
    let name = name_of(checkout, &owner)?;
    let folder = checkout.directory.clone().unwrap_or_else(|| names::path(&shared.config.data, &name));
    Some(Asked { checkout: checkout.clone(), input: input.clone(), owner, name, folder })
}

pub async fn ready(shared: &Arc<Shared>, input: &Value, checkout: &Checkout) -> Result<Option<Ready>, Failure> {
    if shared.config.servers.is_none() {
        return Ok(None);
    }
    let Some(mut asked) = asked(shared, input, checkout) else { return Ok(None) };
    let shared = Arc::clone(shared);
    blocking(move || obtained(&shared, &mut asked)).await?.map(Some)
}

pub async fn prepared(shared: &Arc<Shared>, item: &WorkItem) -> Result<(), Failure> {
    for checkout in shared.checkouts(item) {
        if checkout.id.is_empty() || checkout.directory.as_deref().is_some_and(Path::is_dir) {
            continue;
        }
        let source = shared.store.repository_source(&owner(shared, &item.input), &checkout.id).ok().flatten();
        if source.is_none_or(|source| source.resources) && obtainable(shared, &item.input, &checkout) {
            ready(shared, &item.input, &checkout).await?;
        }
    }
    Ok(())
}

fn obtainable(shared: &Shared, input: &Value, checkout: &Checkout) -> bool {
    let owner = owner(shared, input);
    let saved = name_of(checkout, &owner).and_then(|name| shared.store.work_place(&name).ok().flatten());
    remote_of(shared, &owner, checkout).is_some() || saved.is_some_and(|row| row.work.object.is_some())
}

pub fn again(shared: &Arc<Shared>, kept: &KeptRepository) -> Result<PathBuf, Failure> {
    let data = &shared.config.data;
    let own = names::workspace(&kept.owner, &kept.id);
    let name = kept.place.clone().filter(|place| !area::enforced() || *place == own).unwrap_or(own);
    let folder = names::path(data, &name);
    if workspaces::is_repository(&folder) {
        return Ok(folder);
    }
    let input = Value::Null;
    let checkout = Checkout { id: kept.id.clone(), name: kept.name.clone(), ..Checkout::scratch(&folder) };
    let Some(remote) = kept.remote.as_deref() else {
        let saved = shared.store.work_place(&name).map_err(|error| retry(error.to_string()))?;
        if saved.is_some_and(|row| row.work.object.is_some()) {
            super::bring_now(shared, &name, &kept.owner)?;
            return Ok(folder);
        }
        let why = crate::texts::no_remote(crate::agent::language_of(shared, &input));
        return Err(retry(unobtained(shared, &input, &kept.name, why)));
    };
    let asked = Asked { checkout, input, owner: kept.owner.clone(), name, folder: folder.clone() };
    cloned(shared, &asked, remote)?;
    Ok(folder)
}

pub async fn warm(shared: Arc<Shared>) {
    let Ok(applications) = shared.store.applications() else { return };
    let mut seen = BTreeSet::new();
    for application in applications {
        let Ok(value) = serde_json::to_value(&application) else { continue };
        let input = serde_json::json!({ "application": value });
        for checkout in located(&shared, &input, crate::repos::of_input(&input, None)) {
            let known = shared.store.repository_source(&owner(&shared, &input), &checkout.id).ok().flatten();
            let wanted = known.is_some_and(|source| source.resources);
            let missing = checkout.directory.as_deref().is_none_or(|directory| !directory.is_dir());
            if wanted && missing && seen.insert(checkout.id.clone()) {
                match ready(&shared, &input, &checkout).await {
                    Ok(_) => tracing::info!(repository = checkout.name, "a repository was brought to this server"),
                    Err(error) => {
                        tracing::warn!(?error, repository = checkout.name, "a repository could not be brought");
                    }
                }
            }
        }
    }
}
