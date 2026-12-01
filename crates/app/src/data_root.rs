use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_engine::history::History;
use agent_engine::sessions::{FileSessions, Sessions};

use crate::catalog::{InMemorySessionCatalog, SessionCatalog, SqliteSessionCatalog};
use crate::db::Db;
use crate::degraded::Degraded;
use crate::features::history::{KeptHistory, ReadBy};
use crate::features::memory::Memories;
use crate::providers::{
    DbProviderStore, DbTallies, FileProviderStore, InMemoryProviderStore, InMemoryTallies, ProviderStore, Tallies,
};
use crate::secrets::{InMemorySecretStore, SecretStore};
use crate::shared::Shared;
use crate::shared::sessions::DbSessions;
use crate::spoken::Spoken;
use crate::settings::{DbSettingsStore, FileSettingsStore, InMemorySettingsStore, SettingsStore};

const SESSIONS: &str = "native-sessions";
const PLUGINS: &str = "plugins";
pub(crate) const AGENT_PLUGINS: &str = "agents";
pub(crate) const PROVIDER_PLUGINS: &str = "providers";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kept {
    System { app: Option<PathBuf>, local: Option<PathBuf> },
    Under(PathBuf),
    InMemory { scratch: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot(Kept);

pub(crate) fn former_names(listed: &str) -> Vec<(String, String)> {
    listed
        .split('|')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, command)| (name.trim().to_owned(), command.trim().to_owned()))
        .filter(|(name, command)| !name.is_empty() && !command.is_empty() && *name != brand::NAME)
        .collect()
}

impl DataRoot {
    pub fn system() -> Self {
        Self(Kept::System { app: crate::dirs::app_data_dir(), local: crate::dirs::local_data_dir() })
    }

    pub fn under(folder: impl Into<PathBuf>) -> Self {
        Self(Kept::Under(folder.into()))
    }

    pub fn in_memory() -> Self {
        let scratch = format!("{}-in-memory-{}", brand::COMMAND, uuid::Uuid::new_v4().simple());
        Self(Kept::InMemory { scratch: std::env::temp_dir().join(scratch) })
    }

    pub fn keeps_nothing(&self) -> bool {
        matches!(self.0, Kept::InMemory { .. })
    }

    fn app(&self) -> PathBuf {
        match &self.0 {
            Kept::System { app, .. } => app.clone().unwrap_or_else(std::env::temp_dir),
            Kept::Under(folder) => folder.clone(),
            Kept::InMemory { scratch } => scratch.clone(),
        }
    }

    fn local(&self) -> PathBuf {
        match &self.0 {
            Kept::System { local, .. } => local.clone().unwrap_or_else(std::env::temp_dir),
            Kept::Under(folder) => folder.clone(),
            Kept::InMemory { scratch } => scratch.clone(),
        }
    }

    pub fn users(&self) -> PathBuf {
        self.app().join("users")
    }

    pub fn providers(&self) -> PathBuf {
        self.app().join("providers")
    }

    pub fn memory(&self) -> Option<PathBuf> {
        match &self.0 {
            Kept::System { app, .. } => app.as_ref().map(|app| app.join("memory")),
            Kept::Under(folder) => Some(folder.join("memory")),
            Kept::InMemory { .. } => None,
        }
    }

    pub fn secrets(&self) -> Option<PathBuf> {
        match &self.0 {
            Kept::System { local, .. } => local.clone(),
            Kept::Under(folder) => Some(folder.clone()),
            Kept::InMemory { .. } => None,
        }
    }

    pub fn sessions(&self) -> PathBuf {
        self.local().join(SESSIONS)
    }

    pub fn data(&self) -> PathBuf {
        self.app()
    }

    pub fn logs(&self) -> PathBuf {
        self.local().join("logs")
    }

    fn formers(&self) -> Vec<crate::catalog::former::Former> {
        self.former()
            .into_iter()
            .map(|(name, data, sessions)| crate::catalog::former::Former {
                name,
                database: data.join(crate::db::FILE),
                sessions,
            })
            .collect()
    }

    pub fn former(&self) -> Vec<(String, PathBuf, PathBuf)> {
        if !matches!(self.0, Kept::System { .. }) {
            return Vec::new();
        }
        former_names(brand::history::FORMER.get())
            .into_iter()
            .filter_map(|(name, command)| {
                let data = platform::data_dir(&name, &command)?;
                let local = platform::local_data_dir(&name, &command)?;
                Some((name, data, local.join(SESSIONS)))
            })
            .collect()
    }

    pub fn plugins(&self) -> PathBuf {
        self.local().join(PLUGINS)
    }

    pub fn agent_plugins(&self) -> PathBuf {
        self.plugins().join(AGENT_PLUGINS)
    }

    pub fn provider_plugins(&self) -> PathBuf {
        self.plugins().join(PROVIDER_PLUGINS)
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        [self.users(), self.providers(), self.sessions(), self.plugins()]
            .into_iter()
            .chain(self.memory())
            .chain(self.secrets())
            .collect()
    }

    pub fn at(data: &Path) -> Self {
        let system = Self::system();
        if system.app() == data { system } else { Self::under(data) }
    }

    pub(crate) fn system_wide(&self) -> bool {
        matches!(self.0, Kept::System { .. })
    }

    pub fn holds(&self, path: &Path) -> bool {
        match &self.0 {
            Kept::System { .. } => self.folders().iter().any(|folder| path.starts_with(folder)),
            Kept::Under(folder) => path.starts_with(folder),
            Kept::InMemory { scratch } => path.starts_with(scratch),
        }
    }

    pub fn database(&self) -> Option<PathBuf> {
        match &self.0 {
            Kept::System { app, .. } => app.as_ref().map(|app| app.join(crate::db::FILE)),
            Kept::Under(folder) => Some(folder.join(crate::db::FILE)),
            Kept::InMemory { .. } => None,
        }
    }

    fn db(&self, given: Option<database::Database>) -> (Option<Db>, Degraded) {
        let opened = match (given, self.database()) {
            (Some(database), _) => Db::with_database(database),
            (None, Some(file)) => Db::open(&file),
            (None, None) if self.keeps_nothing() => return (in_memory(), Degraded::default()),
            (None, None) => {
                tracing::error!("no app data folder; sessions and memory last only until the process ends");
                return (in_memory(), Degraded::because("this user has no data folder"));
            }
        };
        match opened {
            Ok(db) => {
                if !db.shared() {
                    self.imported(&db);
                }
                (Some(db), Degraded::default())
            }
            Err(error) => {
                tracing::error!(%error, "the database could not be opened; sessions and memory last only until the process ends");
                (in_memory(), Degraded::because(error.to_string()))
            }
        }
    }

    pub(crate) fn here(&self) -> (Option<Db>, Degraded) {
        self.db(None)
    }

    fn imported(&self, db: &Db) {
        if self.keeps_nothing() {
            return;
        }
        crate::catalog::legacy::import(db, &self.users());
        crate::catalog::former::import(db, &self.app(), &self.sessions(), &self.formers());
        if let Some(memory) = self.memory() {
            crate::features::memory::store::legacy::import(db, &memory);
        }
    }

    pub(crate) fn stores(&self) -> Stores {
        self.stores_on(None)
    }

    pub(crate) fn stores_on(&self, given: Option<database::Database>) -> Stores {
        let sessions: Arc<dyn Sessions> = Arc::new(FileSessions::new(self.sessions()));
        let shared = given.as_ref().is_some_and(database::Database::shared);
        let (db, database) = self.db(given);
        if let Some(db) = db.clone().filter(|_| shared && database.reason().is_none()) {
            return self.on_every_server(db, database);
        }
        let spoken = db.clone().map(|db| Arc::new(Spoken::on(db)));
        let (catalog, memories): (Arc<dyn SessionCatalog>, Memories) = match db {
            Some(db) => (Arc::new(SqliteSessionCatalog::new(db.clone())), Memories::kept_in(db)),
            None => (Arc::new(InMemorySessionCatalog::default()), Memories::only_in_the_process()),
        };
        let readers = ReadBy::default();
        let history: Arc<dyn History> =
            Arc::new(KeptHistory::new(self.clone(), Arc::clone(&catalog), readers.clone()));
        if self.keeps_nothing() {
            return Stores {
                tallies: Arc::new(InMemoryTallies::default()),
                shared: None,
                spoken,
                history,
                readers,
                settings: Arc::new(InMemorySettingsStore::default()),
                catalog,
                memories,
                database,
                providers: Arc::new(InMemoryProviderStore::default()),
                secrets: Arc::new(InMemorySecretStore::default()),
                sessions,
            };
        }
        let secrets = match &self.0 {
            Kept::System { .. } => crate::secrets::system_secrets(None),
            _ => crate::secrets::secrets_in(self.secrets().as_deref()),
        };
        Stores {
            history,
            readers,
            tallies: Arc::new(InMemoryTallies::default()),
            shared: None,
            spoken,
            settings: Arc::new(FileSettingsStore::new(self.users())),
            catalog,
            memories,
            database,
            providers: Arc::new(FileProviderStore::new(self.providers())),
            secrets,
            sessions,
        }
    }
}

impl DataRoot {
    fn on_every_server(&self, db: Db, database: Degraded) -> Stores {
        let shared = Shared::on(db.clone(), &self.data());
        let spoken = Some(Arc::new(Spoken::on(db.clone())));
        let readers = ReadBy::default();
        Stores {
            settings: Arc::new(DbSettingsStore::on(&shared)),
            catalog: Arc::new(SqliteSessionCatalog::new(db.clone())),
            memories: Memories::kept_in(db),
            database,
            providers: Arc::new(DbProviderStore::on(&shared)),
            secrets: crate::secrets::system_secrets(Some(&shared)),
            sessions: Arc::new(DbSessions::on(&shared)),
            history: crate::shared::history::kept(&shared, readers.clone()),
            readers,
            tallies: Arc::new(DbTallies::on(&shared)),
            shared: Some(shared),
            spoken,
        }
    }
}

fn in_memory() -> Option<Db> {
    Db::in_memory().map_err(|error| tracing::error!(%error, "no database could be opened, not even in memory")).ok()
}

pub(crate) struct Stores {
    pub settings: Arc<dyn SettingsStore>,
    pub catalog: Arc<dyn SessionCatalog>,
    pub memories: Memories,
    pub database: Degraded,
    pub providers: Arc<dyn ProviderStore>,
    pub secrets: Arc<dyn SecretStore>,
    pub sessions: Arc<dyn Sessions>,
    pub history: Arc<dyn History>,
    pub readers: ReadBy,
    pub tallies: Arc<dyn Tallies>,
    pub shared: Option<Shared>,
    pub spoken: Option<Arc<Spoken>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_given_folder_holds_every_folder_of_the_root() {
        let given = Path::new("/given/data");
        let root = DataRoot::under(given);

        assert_eq!(root.folders().len(), 6);
        assert!(root.folders().iter().all(|folder| folder.starts_with(given)), "{:?}", root.folders());
        assert_eq!(root.users(), given.join("users"));
        assert_eq!(root.providers(), given.join("providers"));
        assert_eq!(root.memory(), Some(given.join("memory")));
        assert_eq!(root.database(), Some(given.join("app.db")));
        assert_eq!(root.secrets(), Some(given.to_path_buf()));
        assert_eq!(root.sessions(), given.join("native-sessions"));
        assert_eq!(root.plugins(), given.join("plugins"));
        assert_eq!(root.agent_plugins(), given.join("plugins").join("agents"));
        assert_eq!(root.provider_plugins(), given.join("plugins").join("providers"));
    }

    #[test]
    fn a_root_in_memory_keeps_no_vault_and_no_memory_and_its_folders_are_its_own() {
        let (root, other) = (DataRoot::in_memory(), DataRoot::in_memory());

        assert!(root.keeps_nothing());
        assert_eq!((root.secrets(), root.memory(), root.database()), (None, None, None));
        assert!(root.folders().iter().all(|folder| root.holds(folder) && !other.holds(folder)));
        assert!(root.folders().iter().all(|folder| folder.starts_with(std::env::temp_dir()) && !folder.exists()));
        let system = DataRoot::system();
        assert!(root.folders().iter().all(|folder| !system.folders().contains(folder)));
    }

    #[test]
    fn a_database_that_cannot_be_opened_is_said_with_its_reason_and_one_that_opens_or_is_not_wanted_is_not() {
        let data = tempfile::tempdir().expect("data");
        assert_eq!(DataRoot::under(data.path()).stores().database.reason(), None);
        assert_eq!(DataRoot::in_memory().stores().database.reason(), None, "nothing was meant to be kept");

        let newer = rusqlite::Connection::open(data.path().join(crate::db::FILE)).expect("open");
        newer.execute("INSERT INTO schema_version (version) VALUES (9999)", []).expect("a later schema");
        drop(newer);
        let stores = DataRoot::under(data.path()).stores();
        let reason = stores.database.reason().expect("degraded").to_owned();
        assert!(reason.contains("app.db") && reason.contains("newer version"), "{reason}");
        stores.catalog.update(&mut |catalog| {
            catalog.started(&domain::SessionId("s".into()), Path::new("/work"), 1);
        });
        assert_eq!(stores.catalog.read().listed().len(), 1, "the session list still works, in the process only");

        let homeless = DataRoot(Kept::System { app: None, local: None });
        assert_eq!(homeless.stores().database.reason(), Some("this user has no data folder"));
    }

    #[test]
    fn the_system_root_is_where_data_has_always_been() {
        let root = DataRoot::system();
        let app = crate::dirs::app_data_dir();
        let local = crate::dirs::local_data_dir();
        let fallback = std::env::temp_dir;

        assert_eq!(root.users(), app.clone().unwrap_or_else(fallback).join("users"));
        assert_eq!(root.providers(), app.clone().unwrap_or_else(fallback).join("providers"));
        assert_eq!(root.memory(), app.clone().map(|app| app.join("memory")));
        assert_eq!(root.database(), app.map(|app| app.join("app.db")));
        assert_eq!(root.secrets(), local.clone());
        assert_eq!(root.sessions(), local.clone().unwrap_or_else(fallback).join("native-sessions"));
        assert_eq!(root.plugins(), local.unwrap_or_else(fallback).join("plugins"));
    }

    #[test]
    fn the_former_names_are_read_from_their_pairs_leaving_out_the_current_one() {
        let listed = format!("Old=old | Older Lite=older-lite|broken||{}=x|=y", brand::NAME);
        assert_eq!(
            former_names(&listed),
            vec![("Old".to_owned(), "old".to_owned()), ("Older Lite".to_owned(), "older-lite".to_owned())]
        );
        assert!(DataRoot::under(std::env::temp_dir()).former().is_empty(), "only the system folders have a past");
    }
}
