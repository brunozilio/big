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
    let remote = Remote::new(described, place, prefix, &network, chosen.blocked, &brand::user_agent())
        .map_err(|error| error.to_string())?;
    Ok(Objects::remote(data, remote))
}

pub fn configured(data: &Path, providers: &[Arc<dyn Provider>]) -> Result<Objects, String> {
    let objects = chosen(data, Chosen::configured(), providers)?;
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

pub fn clean(objects: &Objects, store: &store::Store) {
    if let Some(unused_for) = days(brand::storage::CACHE_DAYS.get()) {
        objects.forget_unused(&spaces(), unused_for);
    }
    if let Some(unused_for) = days(brand::storage::ORPHAN_DAYS.get()) {
        let removed = crate::orphans::forget(objects, store, unused_for);
        if removed > 0 {
            tracing::info!(removed, "attachments that nothing used were removed");
        }
    }
}
