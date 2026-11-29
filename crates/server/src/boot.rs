use std::future::Future;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use connectors::{Connectors, ReqwestHttp, SystemClock, TokenKeeper};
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

pub async fn run(launch: Launch, stop: impl Future<Output = ()> + Send + 'static) -> Result<(), String> {
    let every = brand::store::SNAPSHOT_EVERY.trim().parse().unwrap_or(0);
    let external = crate::database_runtime::configured_database();
    let coordinated = crate::coordination::enabled()?;
    let providers = connectors::providers::all();
    let redactor = connectors::redaction::redactor(providers.iter().map(AsRef::as_ref));
    let store = if external {
        let store =
            Store::with_database(crate::database_runtime::connect(&providers)?, every).map_err(|error| error.to_string())?;
        if brand::database::MIGRATE_LOCAL.trim().eq_ignore_ascii_case("true") {
            crate::database_runtime::copy_local(&launch.data, &store)?;
        }
        Arc::new(store)
    } else {
        Arc::new(Store::open(&launch.data.join("app.db"), every).map_err(|error| error.to_string())?)
    };
    confined(&launch.data, &store)?;
    let apps = if external { Some(crate::database_runtime::connect(&providers)?) } else { None };
    let services = app::LocalServices::detect_redacting(apps, Arc::clone(&redactor));
    let lease = crate::coordination::lease();
    if coordinated {
        crate::coordination::take_turn(&store, &lease).await;
    }
    crate::trail::attach(Arc::clone(&store), Arc::clone(&redactor));
    crate::outbound::attach(&redactor);
    crate::permissions::install(Arc::clone(&store));
    crate::scope::load_claimed(&store);
    let http = Arc::new(ReqwestHttp::new().map_err(|error| error.message)?);
    let tokens = Arc::new(VaultTokens::new(Arc::clone(&services.secrets)));
    let keeper = TokenKeeper::new(tokens, http.clone(), Arc::new(SystemClock));
    let sink = Arc::new(StoredSettings(Arc::clone(&store)));
    let calls = Arc::new(crate::usage_calls::StoredCalls(Arc::clone(&store)));
    let connectors = Connectors::from_providers(providers, http, keeper).with_redactor(Arc::clone(&redactor));
    let connectors = Arc::new(connectors.with_sink(sink).with_calls(calls));
    crate::connection_ways::narrow(&store, &connectors).await;
    crate::trail::deliver(&store, &connectors)?;
    app::install_spend(Arc::new(crate::usage_calls::StoredSpend(Arc::clone(&store))));
    connectors::memory::install(Arc::new(crate::connector_memory::StoredMemory(Arc::clone(&store))));
    let runtime = tokio::runtime::Handle::current();
    let connected = crate::connected_mcp::for_runs(Arc::clone(&store), Arc::clone(&connectors), runtime);
    let address = launch.listener.local_addr().map_err(|error| error.to_string())?;
    let hub = device_relay::Hub::new();
    let relayed = crate::relay_service::Relayed::new(
        hub.clone(),
        device_relay::Settings::configured(&launch.data),
        launch.data.join("attachments"),
    );
    connectors::device::install(Arc::new(crate::relay_service::ForConnectors::new(relayed.clone(), Arc::clone(&store))));
    let services = services
        .with_applications(crate::memories::applications(Arc::clone(&store)))
        .with_connected_mcp(connected)
        .with_ledger(Arc::new(crate::worklog::StoredWorklog::configured(Arc::clone(&store), Arc::clone(&redactor))))
        .with_device_mcp(app::DeviceMcp::new(Arc::new(relayed)));
    if let Err(error) = crate::mcp::token(&launch.data) {
        tracing::warn!(%error, "the token other agents use for the MCP resources could not be written");
    }
    let client = app::Client::builder().services(services.clone()).build().map_err(|error| error.to_string())?;
    let engine = Arc::new(app::KeyedEngine::new(services.clone()));
    let config = Config::new(Arc::clone(&store), Arc::clone(&connectors), engine.clone(), launch.data.clone())
        .in_repo(launch.repo.clone())
        .with_server(format!("http://127.0.0.1:{}", address.port()));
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
fn confined(data: &std::path::Path, store: &Arc<Store>) -> Result<(), String> {
    crate::isolation::prepare(data, store)
}

#[cfg(not(unix))]
fn confined(_data: &std::path::Path, _store: &Arc<Store>) -> Result<(), String> {
    Ok(())
}
