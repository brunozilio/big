mod cases;
mod events;
mod fixture;
mod mock;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::Map;

pub use fixture::FILE;
use fixture::{ACCOUNTS, Fixture};

use crate::descriptor::ProviderDescriptor;
use crate::provider::Provider;
use crate::scripted::{ENTRY, FOLDER, ScriptedProvider};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub findings: Vec<String>,
    pub ids: BTreeMap<String, BTreeSet<String>>,
}

pub fn connectors(content: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(content.join(FOLDER)) else { return Vec::new() };
    let mut found: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().join(ENTRY).is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    found.sort();
    found
}

pub fn run(content: &Path) -> Report {
    crate::memory::install(Arc::new(crate::memory::MemoryValues::default()));
    let names = connectors(content);
    let checked = platform::parallel::ordered(&names, |name| checked_alone(content, name));
    let mut report = Report { findings: tiers(content), ..Report::default() };
    for (name, (findings, ids)) in names.iter().zip(checked) {
        let shown = format!("conformance {FOLDER}{name}");
        report.findings.extend(findings.into_iter().map(|why| format!("{shown}: {why}")));
        report.ids.insert(name.clone(), ids);
    }
    report
}

fn tiers(content: &Path) -> Vec<String> {
    const FILE: &str = content::declarations::MODEL_TIERS;
    let listed = content::value_in(Some(content), FILE, "tiers").unwrap_or_default();
    let tiers = domain::model_roles::Tiers::read(&listed);
    let unknown = tiers.unknown_purposes().into_iter();
    unknown.map(|(tier, word)| format!("conformance {FILE}: the tier {tier} names the unknown purpose {word}")).collect()
}

fn checked_alone(content: &Path, name: &str) -> (Vec<String>, BTreeSet<String>) {
    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime.block_on(connector(content, name)),
        Err(error) => (vec![format!("the harness could not start: {error}")], BTreeSet::new()),
    }
}

fn fixture_of(content: &Path, name: &str) -> Result<Fixture, String> {
    let path = content.join(FOLDER).join(name).join(FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|_| format!("declares no {FILE}: every connector ships its fixtures"))?;
    fixture::parsed(&text)
}

struct Loader<'a> {
    content: &'a Path,
    entry: String,
    config: Map<String, serde_json::Value>,
}

impl Loader<'_> {
    fn load(&self) -> Result<ScriptedProvider, String> {
        let built = crate::config::Configuration::built();
        ScriptedProvider::configured(Some(self.content), &self.entry, &built, &self.config)
    }
}

pub async fn connector(content: &Path, name: &str) -> (Vec<String>, BTreeSet<String>) {
    let fixture = fixture_of(content, name);
    let config = fixture.as_ref().map(|fixture| fixture.config.clone()).unwrap_or_else(|_| Map::new());
    let loader = Loader { content, entry: format!("{FOLDER}{name}/{ENTRY}"), config };
    let provider = match loader.load() {
        Ok(provider) => provider,
        Err(error) => return (vec![format!("does not load: {error}")], BTreeSet::new()),
    };
    let mut found = declared(&provider);
    let catalog = provider.catalog(domain::Language::default());
    let descriptor = provider.descriptor();
    found.extend(descriptor.actions.iter().flat_map(|action| crate::condition::problems(action, &descriptor.actions)));
    let mut ids = descriptor.published();
    ids.extend(catalog.iter().map(crate::catalog::EventSpec::published));
    match fixture {
        Err(why) => found.push(why),
        Ok(fixture) => {
            found.extend(events::checked(&catalog, &fixture.events, provider.events().is_some()));
            found.extend(events::anchored(&catalog, &descriptor.actions, &fixture));
            found.extend(exercised(&loader, &provider, &fixture).await);
        }
    }
    (found, ids)
}

fn declared(provider: &dyn Provider) -> Vec<String> {
    provider
        .descriptor()
        .actions
        .iter()
        .filter(|action| action.profile.effects.is_empty())
        .map(|action| format!("{} declares no effects: say what it does (read, write, send-external…)", action.name))
        .collect()
}

fn way_of(provider: &dyn Provider, method: Option<&str>) -> Result<ProviderDescriptor, String> {
    let known = provider.alternatives(domain::Language::default());
    match method {
        Some(method) if !known.iter().any(|alternate| alternate.key == method) => {
            Err(format!("names the sign-in {method}, which the connector does not offer"))
        }
        _ => Ok(provider.descriptor().narrowed(provider.offered(method).as_ref())),
    }
}

fn offered_by_way(provider: &dyn Provider, case: &fixture::Case) -> Result<(), String> {
    let way = way_of(provider, case.method.as_deref())?;
    if case.action == ACCOUNTS || way.action(&case.action).is_some() {
        return Ok(());
    }
    if provider.descriptor().action(&case.action).is_some() {
        let method = case.method.as_deref().unwrap_or("main");
        return Err(format!("the {method} sign-in offers no action {}", case.action));
    }
    Err(format!("the connector offers no action {}", case.action))
}

async fn exercised(loader: &Loader<'_>, provider: &dyn Provider, fixture: &Fixture) -> Vec<String> {
    let descriptor = provider.descriptor();
    let mut found = Vec::new();
    let mut covered = BTreeSet::new();
    for case in &fixture.cases {
        if let Err(why) = offered_by_way(provider, case) {
            found.push(format!("{}: {why}", case.name));
            continue;
        }
        covered.insert(case.action.clone());
        let problems = match loader.load() {
            Ok(fresh) => cases::run(&fresh, fixture, case).await,
            Err(error) => vec![format!("does not load again: {error}")],
        };
        found.extend(problems.into_iter().map(|why| format!("{}: {why}", case.name)));
    }
    for action in fixture.handles.keys().filter(|action| *action != ACCOUNTS && descriptor.action(action).is_none()) {
        found.push(format!("handles names {action}, which the connector does not offer"));
    }
    let shown = descriptor.actions.iter().filter(|action| !action.hidden());
    for action in shown.filter(|action| !covered.contains(&action.name)) {
        found.push(format!("{} has no case in {FILE}", action.name));
    }
    found
}

#[cfg(test)]
mod tests;
