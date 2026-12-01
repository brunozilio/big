use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use connectors::{ActionError, ErrorClass, Http, Provider, ReqwestHttp};
use domain::tools::artifact;
use objects::{ATTACHMENTS, Asked, Describe, Failure, Objects, Page, Remote, Request};

const PROBE: &str = "attachments/";

#[derive(Debug)]
struct Described {
    provider: Arc<dyn Provider>,
    http: Arc<dyn Http>,
}

fn failure(error: ActionError) -> Failure {
    match error.class {
        ErrorClass::Auth => Failure::Auth(error.message),
        ErrorClass::Transient | ErrorClass::RateLimited { .. } => Failure::Transient(error.message),
        _ => Failure::Permanent(error.message),
    }
}

impl Described {
    fn source(&self) -> objects::Result<&dyn connectors::ObjectSource> {
        self.provider.objects().ok_or_else(|| Failure::permanent("the connector does not keep objects"))
    }
}

#[async_trait]
impl Describe for Described {
    async fn request(&self, asked: &Asked) -> objects::Result<Request> {
        self.source()?.request(self.http.as_ref(), asked).await.map_err(failure)
    }

    async fn listed(&self, asked: &Asked, body: &str) -> objects::Result<Page> {
        self.source()?.listed(asked, body).map_err(failure)
    }

    async fn failed(&self, asked: &Asked, status: u16, body: &str) -> Failure {
        match self.source() {
            Ok(source) => source.failed(asked, status, body),
            Err(error) => error,
        }
    }
}

fn keeper(named: &str, providers: &[Arc<dyn Provider>]) -> Result<Arc<dyn Provider>, String> {
    let found = providers.iter().find(|provider| provider.descriptor().key.as_str() == named);
    let provider = found.ok_or_else(|| format!("[storage] no connector is called {named}"))?;
    if provider.objects().is_none() {
        return Err(format!("[storage] the connector {named} does not keep objects"));
    }
    Ok(Arc::clone(provider))
}

#[derive(Debug, Clone, Copy)]
pub struct Chosen<'a> {
    pub connector: &'a str,
    pub place: &'a str,
    pub prefix: &'a str,
    pub blocked: &'a str,
}

impl Chosen<'static> {
    fn configured() -> Chosen<'static> {
        Chosen {
            connector: brand::storage::CONNECTOR.get(),
            place: brand::storage::PLACE.get(),
            prefix: brand::storage::PREFIX.get(),
            blocked: brand::storage::BLOCKED.get(),
        }
    }
}

pub fn chosen(data: &Path, chosen: Chosen<'_>, providers: &[Arc<dyn Provider>]) -> Result<Objects, String> {
    let named = chosen.connector.trim();
    if named.is_empty() {
        return Ok(Objects::folder(data));
    }
    let provider = keeper(named, providers)?;
    let http = ReqwestHttp::blocking(chosen.blocked).map_err(|error| error.message)?;
    let described = Arc::new(Described { provider, http: Arc::new(http) });
    let network =
        platform::network::Settings::shared(platform::network::Configured::from_pairs(brand::section("network")));
    let (place, prefix) = (chosen.place.trim(), chosen.prefix.trim());
    let remote = Remote::new(described, place, prefix, network, chosen.blocked, &brand::user_agent())
        .map_err(|error| error.to_string())?;
    Ok(Objects::remote(data, remote))
}

const NOT_CHOSEN: &str = "the shared database in [database] needs a storage every server reaches: set connector and \
                          place in the [storage] section of config.toml; without it attachments, artifacts and saved \
                          work would stay only on this server's disk";

pub fn among_servers(shared: bool, chosen: Chosen<'_>) -> Result<(), String> {
    let missing = shared && (chosen.connector.trim().is_empty() || chosen.place.trim().is_empty());
    if missing { Err(NOT_CHOSEN.to_owned()) } else { Ok(()) }
}

pub fn configured(data: &Path, providers: &[Arc<dyn Provider>]) -> Result<Objects, String> {
    let configured = Chosen::configured();
    among_servers(crate::database_runtime::configured_database(), configured)?;
    chosen(data, configured, providers)
}

pub fn guarded(objects: Objects, store: &Arc<store::Store>) -> Objects {
    objects.guarded(Arc::new(crate::storage_access::Scoped::on(store)))
}

pub fn for_process(data: &Path) -> Result<Objects, String> {
    let named = brand::storage::CONNECTOR.trim();
    let providers = if named.is_empty() { Vec::new() } else { connectors::providers::all() };
    let objects = configured(data, &providers)?;
    let objects = objects.guarded(Arc::new(crate::storage_access::Scoped::later(data.to_path_buf())));
    objects::install(objects.clone());
    Ok(objects)
}

fn days(text: &str) -> Option<Duration> {
    let days: u64 = text.trim().parse().ok().filter(|days| *days > 0)?;
    Some(Duration::from_secs(days * 24 * 60 * 60))
}

fn spaces() -> [&'static str; 3] {
    [ATTACHMENTS, artifact::FOLDER, brand::browser::FILES_FOLDER.get()]
}

fn content_type(name: &str) -> String {
    crate::attachments::kind_of(name).to_owned()
}

pub fn settle(objects: &Objects) {
    if !objects.shared() {
        return;
    }
    let objects = objects.clone();
    let settled = std::thread::Builder::new().name("storage".into()).spawn(move || {
        if let Err(error) = objects.now().list(PROBE, None, 1) {
            tracing::error!(%error, "the configured storage does not answer");
        }
        match objects.adopt(&spaces(), &content_type) {
            Ok(0) => {}
            Ok(files) => tracing::info!(files, "the files of this server were taken to the storage"),
            Err(error) => tracing::error!(%error, "the files of this server were not all taken to the storage"),
        }
    });
    if let Err(error) = settled {
        tracing::warn!(%error, "the files of this server were not taken to the storage");
    }
}

const DAILY_CLAIM: &str = "storage-clean-conversations";
const DAILY_MS: i64 = 23 * 60 * 60 * 1000;
const CLEAN_EVERY: Duration = Duration::from_secs(60 * 60);
const CLAIM: &str = "storage-clean";
const CLAIMED_MS: i64 = 55 * 60 * 1000;

pub fn keep_clean(objects: &Objects, store: &Arc<store::Store>) {
    let (objects, store, holder) = (objects.clone(), Arc::clone(store), uuid::Uuid::new_v4().to_string());
    tokio::spawn(async move {
        let mut turns = tokio::time::interval(CLEAN_EVERY);
        loop {
            turns.tick().await;
            let (objects, store, holder) = (objects.clone(), Arc::clone(&store), holder.clone());
            let cleaned = tokio::task::spawn_blocking(move || clean(&objects, &store, &holder)).await;
            if let Err(error) = cleaned {
                tracing::warn!(%error, "the storage was not cleaned");
            }
        }
    });
}

fn mine(store: &store::Store, name: &str, holder: &str, held_ms: i64) -> bool {
    match database::Claim::take(store.database(), name, holder, held_ms) {
        Ok(taken) => taken.is_some(),
        Err(error) => {
            tracing::warn!(%error, "whose turn it is to clean the storage is unknown");
            false
        }
    }
}

pub fn clean(objects: &Objects, store: &store::Store, holder: &str) {
    if let Some(unused_for) = days(brand::storage::CACHE_DAYS.get()) {
        objects.forget_unused(&spaces(), unused_for);
    }
    if let Some(unused_for) = days(brand::storage::ORPHAN_DAYS.get())
        && mine(store, CLAIM, holder, CLAIMED_MS)
    {
        let removed = crate::orphans::forget(objects, store, unused_for);
        if removed > 0 {
            tracing::info!(removed, "attachments that nothing used were removed");
        }
    }
    if let Some(unused_for) = days(brand::storage::LOOSE_DAYS.get())
        && mine(store, DAILY_CLAIM, &format!("{holder}-{}", uuid::Uuid::new_v4()), DAILY_MS)
    {
        let removed = crate::leftovers::forget(objects, unused_for);
        if removed > 0 {
            tracing::info!(removed, "files whose conversation is gone were removed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named<'a>(connector: &'a str, place: &'a str) -> Chosen<'a> {
        Chosen { connector, place, prefix: "", blocked: "" }
    }

    #[test]
    fn a_shared_database_without_a_storage_is_refused_and_the_keys_to_fill_are_named() {
        for missing in [named("", ""), named("objects", " "), named(" ", "bucket")] {
            let why = among_servers(true, missing).expect_err("refused");
            assert!(["[storage]", "connector", "place", "config.toml"].iter().all(|key| why.contains(key)), "{why}");
        }
        assert_eq!(among_servers(true, named("objects", "bucket")), Ok(()));
        assert_eq!(among_servers(false, named("", "")), Ok(()), "a server of its own keeps its files on its disk");
    }
}
