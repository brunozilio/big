pub(crate) mod big_files;
pub(crate) mod boards;
pub(crate) mod cache;
pub(crate) mod claims;
pub(crate) mod documents;
pub(crate) mod folders;
pub(crate) mod history;
pub mod import;
pub(crate) mod plugin_data;
pub(crate) mod sessions;

use std::path::Path;
use std::sync::Arc;

use agent_engine::sessions::Places;

use crate::db::Db;

use self::cache::Cache;
use self::claims::Claims;
use self::documents::Documents;

pub const SESSION: &str = "session:";
pub(crate) const REFRESH: &str = "refresh:";

#[derive(Clone)]
pub(crate) struct Shared {
    pub db: Db,
    pub claims: Claims,
    pub cache: Arc<Cache>,
    pub places: Places,
}

impl Shared {
    pub(crate) fn on(db: Db, data: &Path) -> Self {
        let mut places = Places::default().under("data", data);
        if let Some(home) = std::env::home_dir() {
            places = places.under("home", &home);
        }
        let cache = Arc::new(Cache::on(&db));
        Self { claims: Claims::on(db.clone()), cache, places, db }
    }

    pub(crate) fn documents(&self) -> Documents {
        Documents::new(self.db.clone(), Arc::clone(&self.cache))
    }
}

pub(crate) fn revision() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
