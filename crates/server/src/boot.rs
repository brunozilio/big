use std::future::Future;
use std::net::{SocketAddr, TcpListener};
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
    pub until_idle: bool,
}

pub(crate) struct Base {
    pub store: Arc<Store>,
    pub services: app::LocalServices,
    pub redactor: Arc<Redactor>,
    pub objects: objects::Objects,
    pub supply: Arc<crate::supply::Supply>,
}

pub(crate) fn store(data: &Path, providers: &[Arc<dyn connectors::Provider>]) -> Result<Arc<Store>, String> {
    let every = brand::store::SNAPSHOT_EVERY.trim().parse().unwrap_or(0);
    if !crate::database_runtime::configured_database() {
        return Store::open(&data.join("app.db"), every).map(Arc::new).map_err(|error| error.to_string());
    }
    let database = crate::database_runtime::connect(providers, "store")?;
    Store::with_database(database, every).map(Arc::new).map_err(|error| error.to_string())
}

pub(crate) fn base(data: &Path) -> Result<Base, String> {
    let external = crate::database_runtime::configured_database();
    let (providers, objects, first) = crate::supply::opened(data)?;
    let redactor = connectors::redaction::redactor(providers.iter().map(AsRef::as_ref));
    let store = store(data, &providers)?;
    let objects = crate::storage::guarded(objects, &store);
    objects::install(objects.clone());
    confined(data, &store)?;
    crate::several::guard(data);
    let supply = crate::supply::Supply::started(first, &store)?;
    let apps = match external {
        true => Some(crate::database_runtime::connect(&providers, "app")?.hearing_with(store.database())),
        false => None,
    };
    if let Some(apps) = &apps {
        crate::database_runtime::counted(store.database(), apps);
    }
    let services = app::LocalServices::on_server(data, apps, Arc::clone(&redactor))?;
    sealed_among_servers(external, services.secrets.unkept())?;
    if external {
        brought_from_this_machine(data, &store, &services)?;
    }
    if services.secrets.apart() {
        crate::browser_logic::keep_key_in(Arc::new(crate::vault::VaultKey(Arc::clone(&services.secrets))));
    }
    let services = services.with_readers(Arc::new(crate::readers::StoredReaders(Arc::clone(&store))));
    Ok(Base { store, services, redactor, objects, supply })
}

fn sealed_among_servers(shared: bool, unkept: Option<String>) -> Result<(), String> {
    let Some(reason) = unkept.filter(|_| shared) else { return Ok(()) };
    Err(format!(
        "the secrets of the shared database cannot be opened: {reason}; every server needs the same key file, named by \
         key_file in the [secrets] section of config.toml"
    ))
}

fn brought_from_this_machine(data: &Path, store: &Arc<Store>, services: &app::LocalServices) -> Result<(), String> {
    if !brand::database::MIGRATE_LOCAL.trim().eq_ignore_ascii_case("true") {
        if services.kept_on_this_machine() {
            tracing::warn!(
                "what was kept on this machine is not in the shared database; migrate_local in [database] brings it"
            );
        }
        return Ok(());
    }
    brought(data, store, services)
}

fn brought(data: &Path, store: &Arc<Store>, services: &app::LocalServices) -> Result<(), String> {
    crate::database_runtime::copy_local(data, store)?;
    services.import_local(&|session| store.recorded_owner(store::ownership::SESSION, session).ok().flatten())
}

pub(crate) async fn wired(base: &Base) -> Result<Arc<Connectors>, String> {
    let (store, redactor) = (&base.store, &base.redactor);
    crate::trail::attach(Arc::clone(store), Arc::clone(redactor));
    crate::outbound::attach(redactor);
    let clock: Arc<dyn connectors::Clock> = Arc::new(SystemClock);
    crate::permissions::install(Arc::clone(store), Arc::new(crate::permissions::Wall(Arc::clone(&clock))));
    crate::exposure::share(store);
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
    let connectors = match store.database().shared() {
        true => connectors.with_limiter(connectors::RateLimiter::among(Arc::new(crate::limits_kept::StoredHolds(Arc::clone(store))))),
        false => connectors,
    };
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
    let tools = crate::mcp::run_connectors::for_runs(
        Arc::clone(store),
        Arc::clone(connectors),
        tokio::runtime::Handle::current(),
    );
    base.services
        .clone()
        .with_connector_mcp(tools)
        .with_applications(crate::memories::applications(Arc::clone(store)))
        .with_connected_mcp(connected)
        .with_desk(Arc::new(crate::conversations::ConversationDesk))
        .with_ledger(Arc::new(crate::worklog::StoredWorklog::configured(Arc::clone(store), Arc::clone(&base.redactor))))
}

const ENDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);
const AUDIT_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

fn gathered(base: &Base, listening: SocketAddr, timing: crate::peers::Timing) -> Result<crate::peers::Peers, String> {
    if brand::coordination::ENABLED.trim().eq_ignore_ascii_case("true") {
        tracing::info!(
            "[coordination] enabled no longer keeps other servers waiting: every server on this database serves and works"
        );
    }
    if !base.store.database().shared() {
        return Ok(crate::peers::Peers::alone());
    }
    let database = crate::database_runtime::url().unwrap_or_default();
    let address = crate::peers::address::reachable(brand::coordination::ADDRESS.get(), listening, &database)?;
    if address.is_none() {
        tracing::info!("[coordination] address is empty: what runs on this server is only reached through it");
    }
    crate::peers::Peers::among(&base.store, &base.services, address, timing)
}

pub async fn run(launch: Launch, stop: impl Future<Output = ()> + Send + 'static) -> Result<(), String> {
    let timing = crate::peers::Timing::configured()?;
    let base = base(&launch.data)?;
    let connectors = wired(&base).await?;
    let address = launch.listener.local_addr().map_err(|error| error.to_string())?;
    let peers = gathered(&base, address, timing)?;
    let hub = browser::Hub::new();
    let screens = screens::Screens::new();
    hub.showing(screens.clone());
    let objects = base.objects.clone();
    crate::storage::settle(&objects);
    crate::storage::keep_clean(&objects, &base.store);
    connectors::browser::install(Arc::new(crate::connector_browser::Browsers::new(
        hub.clone(),
        Arc::clone(&base.store),
        browser::Settings::configured(&launch.data, objects.clone()),
    )));
    let store = Arc::clone(&base.store);
    let post = orchestrator::mail::Post::new(Arc::clone(&store), Arc::clone(&connectors));
    let services = for_runs(&base, &connectors)
        .with_mail(Arc::clone(&post) as Arc<dyn domain::mail::Mail>)
        .with_browser_mcp(crate::browsers::for_runs(&hub, &launch.data, &objects, Arc::clone(&store)));
    crate::browsers::install(&hub, &launch.data, address.port());
    if let Err(error) = crate::mcp::ready(&launch.data, &store) {
        tracing::warn!(%error, "the token other agents use for the MCP resources could not be written");
    }
    let client = app::Client::builder().services(services.clone()).build().map_err(|error| error.to_string())?;
    if let Err(error) = crate::cli::token(&launch.data) {
        tracing::warn!(%error, "the token the command line uses could not be written");
    }
    let engine = Arc::new(app::KeyedEngine::new(services.clone()).watched(crate::cli::watcher()));
    let config = Config::new(Arc::clone(&store), Arc::clone(&connectors), engine.clone(), launch.data.clone())
        .in_repo(launch.repo.clone())
        .with_objects(objects.clone())
        .with_mail(post)
        .with_server(format!("http://127.0.0.1:{}", address.port()));
    let handle = Orchestrator::start(config).map_err(|error| error.to_string())?;
    if let Some(health) = handle.health().filter(|_| store.database().shared()) {
        health.share(Arc::new(crate::limits_kept::StoredHealth(Arc::clone(&store))));
    }
    let remembered = (client.clone(), Arc::clone(&engine));
    std::thread::spawn(move || {
        if let Ok(models) = remembered.0.models() {
            remembered.1.remember(models);
        }
    });
    let leaving = peers.clone();
    let backend = Backend {
        orchestrator: (*handle).clone(),
        store,
        connectors,
        client,
        engine: Some(engine),
        data: launch.data,
        browser: hub,
        screens,
        objects,
        peers,
    };
    let keeping = base.supply.keep(&base.store, backend.clone())?;
    let served = crate::server::serve(launch.listener, backend, page::embedded(), (stop, launch.until_idle)).await;
    drop(keeping);
    let _ = tokio::time::timeout(ENDS_WITHIN, handle.stopped()).await;
    drop(handle);
    leaving.leave();
    let _ = tokio::task::spawn_blocking(|| crate::trail::finish(AUDIT_WITHIN)).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_database_whose_secrets_cannot_be_opened_is_refused_and_a_server_of_its_own_is_not() {
        let unkept = Some("the secrets key file /run/key cannot be read".to_owned());
        let why = sealed_among_servers(true, unkept.clone()).expect_err("refused");
        assert!(["[secrets]", "key_file", "config.toml"].iter().all(|key| why.contains(key)), "{why}");
        assert_eq!(sealed_among_servers(false, unkept), Ok(()));
        assert_eq!(sealed_among_servers(true, None), Ok(()));
    }

    struct Homeless;

    impl app::Homes for Homeless {
        fn home(&self) -> Option<PathBuf> {
            None
        }
    }

    fn opened(url: &str, schema: &str) -> database::Database {
        let joined = if url.contains('?') { '&' } else { '?' };
        let url = format!("{url}{joined}options=-csearch_path%3D{schema}");
        database::Database::postgres(&database::Target { url, ca_file: String::new() }).expect("connect")
    }

    fn listed(services: &app::LocalServices) -> Vec<String> {
        let client = app::Client::builder().services(services.clone()).build().expect("client");
        client.sessions().expect("sessions").into_iter().map(|one| one.session.0).collect()
    }

    fn brought_to(url: &str, data: &Path, copied_before_the_tables: bool) -> Vec<String> {
        let schema = format!("t_{}", uuid::Uuid::new_v4().simple());
        let admin = opened(url, "public");
        admin.write(|conn| conn.batch(&format!("CREATE SCHEMA {schema}"))).expect("schema");
        let store = Arc::new(Store::with_database(opened(url, &schema), 0).expect("store"));
        if copied_before_the_tables {
            crate::database_runtime::copy_local(data, &store).expect("as earlier versions did");
        }
        let redactor = connectors::redaction::redactor(std::iter::empty());
        let mut services = app::LocalServices::on_server(data, Some(opened(url, &schema)), redactor).expect("services");
        services.homes = Arc::new(Homeless);
        brought(data, &store, &services).expect("brought");
        brought(data, &store, &services).expect("and again");
        assert_eq!(store.preference("kept").ok().flatten(), Some(serde_json::json!("from the file")));
        let listed = listed(&services);
        drop((store, services));
        admin.write(|conn| conn.batch(&format!("DROP SCHEMA {schema} CASCADE"))).expect("dropped");
        listed
    }

    #[test]
    #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
    fn the_session_list_is_brought_also_when_the_rows_were_copied_before_its_table_existed() {
        let Some(url) = platform::environment::var("DATABASE_TEST_URL").filter(|url| !url.is_empty()) else { return };
        let data = tempfile::tempdir().expect("data");
        let local = Store::open(&data.path().join("app.db"), 0).expect("local");
        local.set_preference("kept", &serde_json::json!("from the file")).expect("preference");
        drop(local);
        let engine = agent_engine::fake::FakeEngine::new(Vec::new(), Vec::new());
        drop(app::LocalServices::with_engine(Arc::new(engine)).kept_in(data.path()));
        let file = database::Database::sqlite(&data.path().join("app.db")).expect("file");
        file.write(|conn| {
            conn.execute(
                "INSERT INTO sessions (session, cwd, created, updated, status) VALUES ('s-1', '/w', 5, 5, 'done')",
                &[],
            )
        })
        .expect("session");
        drop(file);
        assert_eq!(brought_to(&url, data.path(), false), ["s-1"]);
        assert_eq!(brought_to(&url, data.path(), true), ["s-1"]);
    }
}
