use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_engine::AgentEngine;
use agent_engine::sessions::Sessions;
use domain::redact::Redactor;

use crate::data_root::DataRoot;
use crate::extensions::Extensions;
use crate::providers::ModelProviders;
use crate::settings::SettingsStore;

type ServersOf = Arc<dyn Fn(Option<&str>) -> Vec<domain::mcp::RemoteMcp> + Send + Sync>;

#[derive(Clone, Default)]
pub struct ConnectedMcp(Option<ServersOf>);

impl ConnectedMcp {
    pub fn new(servers: impl Fn(Option<&str>) -> Vec<domain::mcp::RemoteMcp> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(servers)))
    }

    pub fn servers(&self, owner: Option<&str>) -> Vec<domain::mcp::RemoteMcp> {
        self.0.as_ref().map(|servers| servers(owner)).unwrap_or_default()
    }
}

impl std::fmt::Debug for ConnectedMcp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ConnectedMcp").field(&self.0.is_some()).finish()
    }
}

#[derive(Debug, Clone)]
pub struct ConnectorAsk {
    pub owner: Option<String>,
    pub folder: PathBuf,
    pub reads: domain::label::SessionReads,
}

type ConnectorsOf = Arc<dyn Fn(ConnectorAsk) -> Option<domain::mcp::LocalMcp> + Send + Sync>;

#[derive(Clone, Default)]
pub struct ConnectorMcp(Option<ConnectorsOf>);

impl ConnectorMcp {
    pub fn new(server: impl Fn(ConnectorAsk) -> Option<domain::mcp::LocalMcp> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(server)))
    }

    pub fn for_run(&self, ask: impl FnOnce() -> ConnectorAsk) -> Option<domain::mcp::LocalMcp> {
        self.0.as_ref().and_then(|server| server(ask()))
    }
}

impl std::fmt::Debug for ConnectorMcp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ConnectorMcp").field(&self.0.is_some()).finish()
    }
}

pub type BrowserAsk = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

type BrowserOf = Arc<dyn Fn(&str, Vec<PathBuf>, Option<BrowserAsk>) -> Option<domain::mcp::LocalMcp> + Send + Sync>;

type BrowserNaming = Arc<dyn Fn(&str, Option<&str>) + Send + Sync>;

#[derive(Clone, Default)]
pub struct BrowserMcp(Option<BrowserOf>, Option<BrowserNaming>);

impl BrowserMcp {
    pub fn new(
        server: impl Fn(&str, Vec<PathBuf>, Option<BrowserAsk>) -> Option<domain::mcp::LocalMcp> + Send + Sync + 'static,
    ) -> Self {
        Self(Some(Arc::new(server)), None)
    }

    pub fn naming(mut self, naming: impl Fn(&str, Option<&str>) + Send + Sync + 'static) -> Self {
        self.1 = Some(Arc::new(naming));
        self
    }

    pub fn named(&self, key: &str, conversation: Option<&str>) {
        if let Some(naming) = &self.1 {
            naming(key, conversation);
        }
    }

    pub fn for_run(
        &self,
        session: &str,
        roots: Vec<PathBuf>,
        ask: Option<BrowserAsk>,
    ) -> Option<domain::mcp::LocalMcp> {
        self.0.as_ref().and_then(|server| server(session, roots, ask))
    }
}

impl std::fmt::Debug for BrowserMcp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("BrowserMcp").field(&self.0.is_some()).finish()
    }
}

#[derive(Clone)]
pub struct LocalServices {
    pub engine: Arc<dyn AgentEngine>,
    pub root: DataRoot,
    pub settings: Arc<dyn SettingsStore>,
    pub catalog: Arc<dyn crate::SessionCatalog>,
    pub memories: crate::features::memory::Memories,
    pub database: crate::Degraded,
    pub sessions: Arc<dyn Sessions>,
    pub extensions: Extensions,
    pub providers: ModelProviders,
    pub homes: Arc<dyn crate::Homes>,
    pub mcp_auth: crate::McpAuth,
    pub secrets: Arc<dyn crate::SecretStore>,
    pub connected_mcp: ConnectedMcp,
    pub connector_mcp: ConnectorMcp,
    pub browser_mcp: BrowserMcp,
    pub ledger: Option<domain::workflow::ledger::HostLedger>,
    pub desk: Option<domain::workflow::desk::HostDesk>,
    pub mail: Option<domain::mail::HostMail>,
    pub spoken: Option<Arc<crate::Spoken>>,
    pub(crate) shared: Option<crate::shared::Shared>,
    pub(crate) readers: crate::features::history::ReadBy,
    pub(crate) exporter: Option<crate::features::trace::export::Exporter>,
}

impl std::fmt::Debug for LocalServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalServices").field("root", &self.root).finish_non_exhaustive()
    }
}

impl LocalServices {
    pub fn detect() -> Self {
        Self::detected(DataRoot::system(), None, None)
    }

    pub fn on_server(
        data: &Path,
        database: Option<database::Database>,
        redactor: Arc<Redactor>,
    ) -> Result<Self, String> {
        let shared = database.as_ref().is_some_and(database::Database::shared);
        let services = Self::detected(DataRoot::at(data), database, Some(redactor));
        match services.database.reason() {
            Some(reason) if shared => Err(format!("the shared database could not be used: {reason}")),
            _ => Ok(services),
        }
    }

    pub fn kept_on_this_machine(&self) -> bool {
        crate::shared::import::anything_kept(&self.root, self.home().as_deref())
    }

    pub fn with_secrets_key(mut self, key: [u8; 32]) -> Result<Self, String> {
        if let Some(shared) = &self.shared {
            let kept = crate::secrets::rows_with(shared, key)?;
            self.providers = self.providers.with_secrets(Arc::clone(&kept));
            self.mcp_auth = self.mcp_auth.with_secrets(Arc::clone(&kept));
            self.secrets = kept;
        }
        Ok(self)
    }

    pub fn server(&self) -> Option<&str> {
        self.shared.as_ref().map(|shared| shared.claims.server())
    }

    pub fn answering(&self) -> usize {
        self.shared.as_ref().map_or(0, |shared| shared.claims.count(crate::shared::SESSION))
    }

    #[cfg(test)]
    pub(crate) fn on_database(root: DataRoot, database: database::Database, secrets: crate::secrets::Key) -> Self {
        let services = Self::detected(root, Some(database), None).with_secrets_key(secrets);
        Self { homes: Arc::new(crate::OwnerHome::none()), ..services.expect("secrets") }
    }

    pub fn import_local(&self, owner_of: &crate::shared::import::OwnerOf<'_>) -> Result<(), String> {
        match &self.shared {
            Some(shared) => crate::shared::import::local(self, shared, owner_of),
            None => Ok(()),
        }
    }

    fn detected(root: DataRoot, database: Option<database::Database>, redactor: Option<Arc<Redactor>>) -> Self {
        let stores = root.stores_on(database);
        let mut engine = crate::engine::build(&stores, &root);
        if let Some(redactor) = &redactor {
            engine = engine.with_redactor(Arc::clone(redactor));
        }
        let mut services = Self::of(Arc::new(engine), root, stores);
        services.homes = Arc::new(crate::OwnerHome::system());
        match redactor {
            Some(redactor) => services.with_redactor(redactor),
            None => services,
        }
    }

    pub fn with_redactor(mut self, redactor: Arc<Redactor>) -> Self {
        if let Some(exporter) = &self.exporter {
            exporter.capturing(crate::features::trace::configured::policy(&redactor));
        }
        self.memories = self.memories.with_redactor(redactor);
        self
    }

    pub fn gate(&self, cwd: &Path) -> agent_engine::scope::Scope {
        agent_engine::scope::Scope::at(cwd, self.home().as_deref())
    }

    pub fn with_engine(engine: Arc<dyn AgentEngine>) -> Self {
        Self::in_root(engine, DataRoot::in_memory())
    }

    pub fn in_root(engine: Arc<dyn AgentEngine>, root: DataRoot) -> Self {
        let stores = root.stores();
        Self::of(engine, root, stores)
    }

    fn of(engine: Arc<dyn AgentEngine>, root: DataRoot, stores: crate::data_root::Stores) -> Self {
        let http = Arc::new(agent_engine::model::http::NetHttp);
        Self {
            engine,
            root,
            settings: stores.settings,
            catalog: stores.catalog,
            exporter: crate::features::trace::configured::exporter(&stores.sessions, stores.memories.redactor()),
            memories: stores.memories,
            database: stores.database,
            sessions: stores.sessions,
            extensions: Extensions,
            providers: ModelProviders::new(stores.providers, Arc::clone(&stores.secrets)).with_tallies(stores.tallies),
            homes: Arc::new(crate::OwnerHome::none()),
            mcp_auth: crate::McpAuth::new(Arc::clone(&stores.secrets), http),
            secrets: stores.secrets,
            connected_mcp: ConnectedMcp::default(),
            connector_mcp: ConnectorMcp::default(),
            browser_mcp: BrowserMcp::default(),
            ledger: None,
            desk: None,
            mail: None,
            readers: stores.readers,
            spoken: stores.spoken,
            shared: stores.shared,
        }
    }

    pub fn with_browser_mcp(mut self, browser: BrowserMcp) -> Self {
        self.browser_mcp = browser;
        self
    }

    pub fn with_applications(mut self, applications: crate::features::memory::ApplicationOf) -> Self {
        self.memories = self.memories.with_applications(applications);
        self
    }

    pub fn with_readers(self, readers: Arc<dyn crate::Readers>) -> Self {
        self.readers.install(readers);
        self
    }

    pub fn with_ledger(mut self, ledger: std::sync::Arc<dyn domain::workflow::ledger::Ledger>) -> Self {
        self.ledger = Some(domain::workflow::ledger::HostLedger(ledger));
        self
    }

    pub fn with_desk(mut self, desk: std::sync::Arc<dyn domain::workflow::desk::Desk>) -> Self {
        self.desk = Some(domain::workflow::desk::HostDesk(desk));
        self
    }

    pub fn with_mail(mut self, mail: std::sync::Arc<dyn domain::mail::Mail>) -> Self {
        self.mail = Some(domain::mail::HostMail(mail));
        self
    }

    pub fn with_connected_mcp(mut self, connected: ConnectedMcp) -> Self {
        self.connected_mcp = connected;
        self
    }

    pub fn with_connector_mcp(mut self, connectors: ConnectorMcp) -> Self {
        self.connector_mcp = connectors;
        self
    }

    pub fn home(&self) -> Option<PathBuf> {
        self.homes.home()
    }

    pub fn kept_in(self, data: &Path) -> Self {
        let root = DataRoot::under(data);
        let stores = root.stores();
        Self {
            root,
            settings: stores.settings,
            catalog: stores.catalog,
            memories: stores.memories.with_redactor(Arc::clone(self.memories.redactor())),
            database: stores.database,
            exporter: crate::features::trace::configured::exporter(&stores.sessions, self.memories.redactor()),
            sessions: stores.sessions,
            providers: self.providers.with_store(stores.providers).with_secrets(Arc::clone(&stores.secrets)),
            mcp_auth: self.mcp_auth.with_secrets(Arc::clone(&stores.secrets)),
            secrets: stores.secrets,
            spoken: stores.spoken,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_engine::fake::FakeEngine;

    use super::*;

    fn engine() -> Arc<dyn AgentEngine> {
        Arc::new(FakeEngine::new(Vec::new(), Vec::new()))
    }

    #[test]
    fn kept_in_keeps_everything_in_the_given_folder() {
        let data = tempfile::tempdir().expect("temp dir");
        let services = LocalServices::with_engine(engine()).kept_in(data.path());
        llm_providers::testing::install();

        services.settings.save(&serde_json::json!({"model": "m"})).expect("save");
        services.catalog.update(&mut |catalog| {
            catalog.started(&domain::SessionId("s".into()), Path::new("/work"), 1);
        });
        services.providers.connect(domain::ModelProvider::new("keyed"), "sk-proj-0123456789abcd");

        let remember = domain::MemoryEdit::Remember {
            kind: domain::MemoryKind::Semantic,
            text: "Uses wgpu".into(),
            tags: Vec::new(),
            touches: Vec::new(),
            scope: Default::default(),
        };
        let by = domain::Provenance { author: domain::Author::User, now: 5, origin: None, lineage: None, owner: None };
        crate::features::memory::of(&services).edit(Path::new("/work"), &[remember], by).expect("memory");

        for kept in ["app.db", "providers/local/providers.json"] {
            assert!(data.path().join(kept).is_file(), "{kept}");
        }
        assert!(!data.path().join("users/local/sessions.json").exists(), "the catalog is in the database");
        assert!(!data.path().join("memory").exists(), "and so is the memory");
        let reopened = LocalServices::with_engine(engine()).kept_in(data.path());
        assert_eq!(reopened.catalog.read().listed().len(), 1);
        assert_eq!(crate::features::memory::of(&reopened).load(Path::new("/work")).memories.len(), 1);
        assert!(data.path().join("secrets.json").is_file() && data.path().join("secrets.key").is_file());
        assert!(services.root.folders().iter().all(|folder| folder.starts_with(data.path())));
    }

    #[test]
    fn the_redactor_handed_in_reaches_the_memory_and_survives_a_move_of_the_data() {
        let rules = serde_json::json!({ "prefixes": [{ "name": "echo", "prefix": "echo_", "min": 12 }] });
        let (redactor, _) = Redactor::compiled(domain::redact::Rules::read(&rules).unwrap_or_default());
        let data = tempfile::tempdir().expect("temp dir");
        let services = LocalServices::with_engine(engine()).with_redactor(Arc::new(redactor)).kept_in(data.path());
        let remember = domain::MemoryEdit::Remember {
            kind: domain::MemoryKind::Semantic,
            text: "The hook key is echo_0123456789".into(),
            tags: Vec::new(),
            touches: Vec::new(),
            scope: Default::default(),
        };
        let by = domain::Provenance { author: domain::Author::User, now: 5, origin: None, lineage: None, owner: None };
        let memories = crate::features::memory::of(&services);
        memories.edit(Path::new("/work"), &[remember], by).expect("memory");
        let kept: Vec<String> = memories.load(Path::new("/work")).memories.into_iter().map(|memory| memory.text).collect();
        assert_eq!(kept, ["The hook key is [redacted]"]);
    }

    #[test]
    fn services_built_for_a_test_keep_nothing_on_this_machine() {
        let system = DataRoot::system();
        let before: Vec<bool> = system.folders().iter().map(|folder| folder.exists()).collect();

        let services = LocalServices::with_engine(engine());
        llm_providers::testing::install();
        services.settings.save(&serde_json::json!({"model": "m"})).expect("save");
        services.providers.connect(domain::ModelProvider::new("keyed"), "sk-proj-0123456789abcd");
        services.catalog.update(&mut |catalog| {
            catalog.started(&domain::SessionId("s".into()), Path::new("/work"), 1);
        });

        assert!(services.root.keeps_nothing());
        assert_eq!(services.home(), None, "the machine's home is not read either");
        assert!(services.root.folders().iter().all(|folder| !system.holds(folder) && !folder.exists()));
        assert_eq!(services.settings.load(), Some(serde_json::json!({"model": "m"})), "kept, in memory");
        let after: Vec<bool> = system.folders().iter().map(|folder| folder.exists()).collect();
        assert_eq!(before, after, "nothing was made where the user's data lives");
    }
}
