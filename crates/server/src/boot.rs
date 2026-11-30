use std::future::Future;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use connectors::{Connectors, ReqwestHttp, SystemClock, TokenKeeper};
use domain::redact::Redactor;
use orchestrator::{Config, Orchestrator};
use store::Store;

use crate::backend::Backend;
use crate::connections::StoredSettings;
use crate::vault::VaultTokens;

#[derive(Debug)]
pub struct Launch {
    pub repo: PathBuf,
    pub data: PathBuf,
    pub listener: TcpListener,
}

pub(crate) struct Base {
    pub store: Arc<Store>,
    pub services: app::LocalServices,
    pub redactor: Arc<Redactor>,
}

pub(crate) fn base(data: &Path) -> Result<Base, String> {
    let every = brand::store::SNAPSHOT_EVERY.trim().parse().unwrap_or(0);
    let external = crate::database_runtime::configured_database();
    let providers = connectors::providers::all();
    let redactor = connectors::redaction::redactor(providers.iter().map(AsRef::as_ref));
    let store = if external {
        let store = Store::with_database(crate::database_runtime::connect(&providers)?, every)
            .map_err(|error| error.to_string())?;
        if brand::database::MIGRATE_LOCAL.trim().eq_ignore_ascii_case("true") {
            crate::database_runtime::copy_local(data, &store)?;
        }
        Arc::new(store)
    } else {
        Arc::new(Store::open(&data.join("app.db"), every).map_err(|error| error.to_string())?)
    };
    confined(data, &store)?;
    let apps = if external { Some(crate::database_runtime::connect(&providers)?) } else { None };
    let services = app::LocalServices::detect_redacting(apps, Arc::clone(&redactor));
    Ok(Base { store, services, redactor })
}

pub(crate) async fn wired(base: &Base) -> Result<Arc<Connectors>, String> {
    let (store, redactor) = (&base.store, &base.redactor);
    crate::trail::attach(Arc::clone(store), Arc::clone(redactor));
    crate::outbound::attach(redactor);
    let clock: Arc<dyn connectors::Clock> = Arc::new(SystemClock);
    crate::permissions::install(Arc::clone(store), Arc::new(crate::permissions::Wall(Arc::clone(&clock))));
    crate::scope::load_claimed(store);
    crate::directory::ensure_local(store);
    let http = Arc::new(ReqwestHttp::new().map_err(|error| error.message)?);
    let tokens = Arc::new(VaultTokens::new(Arc::clone(&base.services.secrets)));
    let keeper = TokenKeeper::new(tokens, http.clone(), clock);
    let sink = Arc::new(StoredSettings(Arc::clone(store)));
    let calls = Arc::new(crate::usage_calls::StoredCalls(Arc::clone(store)));
    let connectors = Connectors::from_providers(connectors::providers::all(), http, keeper)
        .with_redactor(Arc::clone(redactor))
        .with_sink(sink)
        .with_calls(calls);
    let connectors = Arc::new(connectors);
    crate::connection_ways::narrow(store, &connectors).await;
    crate::trail::deliver(store, &connectors)?;
    app::install_spend(Arc::new(crate::usage_calls::StoredSpend(Arc::clone(store))));
    connectors::memory::install(Arc::new(crate::connector_memory::StoredMemory(Arc::clone(store))));
    Ok(connectors)
}

pub(crate) fn for_runs(base: &Base, connectors: &Arc<Connectors>) -> app::LocalServices {
    let store = &base.store;
    let connected =
        crate::connected_mcp::for_runs(Arc::clone(store), Arc::clone(connectors), tokio::runtime::Handle::current());
    base.services
        .clone()
        .with_applications(crate::memories::applications(Arc::clone(store)))
        .with_connected_mcp(connected)
        .with_ledger(Arc::new(crate::worklog::StoredWorklog::configured(Arc::clone(store), Arc::clone(&base.redactor))))
}

pub async fn run(launch: Launch, stop: impl Future<Output = ()> + Send + 'static) -> Result<(), String> {
    let coordinated = crate::coordination::enabled()?;
    let base = base(&launch.data)?;
    let lease = crate::coordination::lease();
    if coordinated {
        crate::coordination::take_turn(&base.store, &lease).await;
    }
    let connectors = wired(&base).await?;
    let address = launch.listener.local_addr().map_err(|error| error.to_string())?;
    let hub = device_relay::Hub::new();
    let relayed = crate::relay_service::Relayed::new(
        hub.clone(),
        device_relay::Settings::configured(&launch.data),
        launch.data.join("attachments"),
    );
    let store = Arc::clone(&base.store);
    connectors::device::install(Arc::new(crate::relay_service::ForConnectors::new(
        relayed.clone(),
        Arc::clone(&store),
    )));
    let services = for_runs(&base, &connectors).with_device_mcp(app::DeviceMcp::new(Arc::new(relayed)));
    if let Err(error) = crate::mcp::token(&launch.data) {
        tracing::warn!(%error, "the token other agents use for the MCP resources could not be written");
    }
    let client = app::Client::builder().services(services.clone()).build().map_err(|error| error.to_string())?;
    if let Err(error) = crate::cli::token(&launch.data) {
        tracing::warn!(%error, "the token the command line uses could not be written");
    }
    let engine = Arc::new(app::KeyedEngine::new(services.clone()).watched(crate::cli::watcher()));
    let mut config = Config::new(Arc::clone(&store), Arc::clone(&connectors), engine.clone(), launch.data.clone())
        .in_repo(launch.repo.clone())
        .with_server(format!("http://127.0.0.1:{}", address.port()));
    config.may_run = crate::roles::may_run(Arc::clone(&store));
    let handle = Orchestrator::start(config).map_err(|error| error.to_string())?;
    if coordinated {
        let stopping = (*handle).clone();
        crate::coordination::keep_turn(Arc::clone(&store), lease.clone(), move || stopping.shutdown());
    }
    let remembered = (client.clone(), Arc::clone(&engine));
    std::thread::spawn(move || {
        if let Ok(models) = remembered.0.models() {
            remembered.1.remember(models);
        }
    });
    let kept = Arc::clone(&store);
    let backend = Backend {
        orchestrator: (*handle).clone(),
        store,
        connectors,
        client,
        engine: Some(engine),
        data: launch.data,
        devices: hub,
    };
    let served = crate::server::serve(launch.listener, backend, page::embedded(), stop).await;
    drop(handle);
    if coordinated {
        crate::coordination::release(&kept, &lease);
    }
    served.map_err(|error| error.to_string())
}

#[cfg(unix)]
fn confined(data: &Path, store: &Arc<Store>) -> Result<(), String> {
    crate::isolation::prepare(data, store)
}

#[cfg(not(unix))]
fn confined(_data: &Path, _store: &Arc<Store>) -> Result<(), String> {
    Ok(())
}
