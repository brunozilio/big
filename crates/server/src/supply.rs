use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::http::StatusCode;
use connectors::Provider;
use objects::Objects;
use packages::{Edits, Kept, Packages, Pinned, Reach, Synced, Unready};
use store::Store;

use crate::backend::Backend;
use crate::error::{ApiError, ApiResult, said};

#[derive(Debug)]
pub struct Stored(pub Arc<Store>);

impl Reach for Stored {
    fn database(&self) -> &database::Database {
        self.0.database()
    }
}

pub struct Supply {
    packages: Option<Packages>,
    edits: Option<Arc<Edits>>,
    wake: Wake,
}

impl std::fmt::Debug for Supply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Supply").field("packages", &self.packages).field("edits", &self.edits).finish_non_exhaustive()
    }
}

type Wake = Arc<Mutex<Option<Sender<()>>>>;

fn woken(wake: &Wake) {
    if let Some(sender) = wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        let _ = sender.send(());
    }
}

const BEHIND_AGAIN: Duration = Duration::from_secs(5);

fn every() -> Duration {
    Duration::from_secs(brand::content::SHARED_SECONDS.trim().parse().unwrap_or(30).max(1))
}

#[derive(Debug)]
pub struct First {
    packages: Option<Packages>,
    synced: Synced,
    pub changed: bool,
}

fn here(packages: &Packages, error: String) -> Result<Synced, String> {
    let Some(synced) = packages.already_here() else {
        return Err(format!("the packages of this deployment could not be installed, so it does not start: {error}"));
    };
    tracing::error!(%error, version = synced.version, "this server starts with the packages it already has and keeps trying");
    packages::set_behind(Some(error));
    Ok(synced)
}

const TURN_WAITS: Duration = Duration::from_secs(10);

pub fn turn_begins(store: &Arc<Store>, session: &str, waits: bool) -> ApiResult<()> {
    let wait = if waits { TURN_WAITS } else { Duration::ZERO };
    packages::turn_begins(&Stored(Arc::clone(store)), session, wait).map_err(|unready| match unready {
        Unready::Failed(error) => ApiError::failed(error),
        Unready::Behind(error) => {
            tracing::warn!(error, session, "a turn waits for the content of this server");
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "content_behind",
                said(
                    "This server is still installing the content of this conversation. Try again in a moment.",
                    "Este servidor todavía está instalando el contenido de esta conversación. Inténtalo de nuevo en un momento.",
                    "Este servidor ainda está instalando o conteúdo desta conversa. Tente de novo em instantes.",
                ),
            )
        }
    })
}

pub fn behind() -> Option<String> {
    packages::behind()
}

pub fn first(data: &Path, objects: &Objects) -> Result<First, String> {
    if !objects.shared() {
        return Ok(First { packages: None, synced: Synced::default(), changed: false });
    }
    let packages = Packages::new(Kept::on(objects.clone()), data);
    let synced = match packages.sync() {
        Ok(synced) => synced,
        Err(error) => here(&packages, error)?,
    };
    let changed = !synced.changed.is_empty();
    if changed {
        tracing::info!(version = synced.version, changed = ?synced.changed, "the packages of the deployment were installed");
    }
    Ok(First { packages: Some(packages), synced, changed })
}

pub type Opened = (Vec<Arc<dyn Provider>>, Objects, First);

pub fn opened(data: &Path) -> Result<Opened, String> {
    let providers = connectors::providers::all();
    let objects = crate::storage::configured(data, &providers)?;
    let first = first(data, &objects)?;
    if !first.changed {
        return Ok((providers, objects, first));
    }
    orchestrator::linked::relink(&data.join(crate::reload::LINKS_FOLDER));
    let providers = connectors::providers::all();
    let objects = crate::storage::configured(data, &providers)?;
    Ok((providers, objects, first))
}

fn edits(store: &Arc<Store>, root: &Path, wake: &Wake) -> Result<Arc<Edits>, String> {
    let wake = Arc::clone(wake);
    let reach: Arc<dyn Reach> = Arc::new(Stored(Arc::clone(store)));
    let edits = Edits::open(reach, root, Box::new(move || woken(&wake)))?;
    if brand::database::MIGRATE_LOCAL.trim().eq_ignore_ascii_case("true") {
        let brought = edits.bring("")?;
        if !brought.is_empty() {
            tracing::info!(?brought, "the content edited on this machine was brought to the shared database");
        }
    }
    edits.sync()?;
    let aside = edits.set_aside()?;
    if !aside.is_empty() {
        tracing::warn!(?aside, "content edited only on this machine was set aside: the shared database does not have it");
    }
    Ok(Arc::new(edits))
}

impl Supply {
    pub fn started(first: First, store: &Arc<Store>) -> Result<Arc<Supply>, String> {
        let wake: Wake = Arc::default();
        let shared = store.database().shared();
        let edits = match packages::editable().filter(|_| shared) {
            Some(root) => Some(edits(store, &root, &wake)?),
            None => None,
        };
        if let Some(edits) = &edits {
            packages::share_edits(edits);
        }
        if shared {
            packages::share_pins(Pinned::open(Arc::new(Stored(Arc::clone(store))))?);
        }
        let supply = Supply { packages: first.packages, edits, wake };
        if shared || supply.shared() {
            packages::run(first.synced.version, &first.synced.print, supply.head());
        }
        Ok(Arc::new(supply))
    }

    fn shared(&self) -> bool {
        self.packages.is_some() || self.edits.is_some()
    }

    fn head(&self) -> i64 {
        self.edits.as_ref().map_or(0, |edits| edits.head())
    }

    fn turn(&self, reload: &dyn Fn()) -> Result<(), String> {
        let taken = self.took(reload);
        packages::set_behind(taken.as_ref().err().cloned());
        taken
    }

    fn took(&self, reload: &dyn Fn()) -> Result<(), String> {
        if let Some(edits) = &self.edits {
            edits.sync()?;
        }
        let synced = self.packages.as_ref().map(Packages::sync).transpose()?.unwrap_or_default();
        let head = self.head();
        if packages::running().is_none_or(|now| (now.packages, now.edits) != (synced.version, head)) {
            reload();
        }
        packages::run(synced.version, &synced.print, head);
        Ok(())
    }

    pub fn keep(self: &Arc<Self>, store: &Arc<Store>, backend: Backend) -> Result<Option<Keeping>, String> {
        if !self.shared() {
            return Ok(None);
        }
        let (sender, woken_by) = mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        let asked = Arc::clone(&self.wake);
        packages::asked_by(Arc::new(move || woken(&asked)));
        let heard = Arc::clone(&self.wake);
        let hear: Arc<dyn Fn(database::Heard) + Send + Sync> = Arc::new(move |_| woken(&heard));
        let listener = store.database().listen(packages::CHANNEL, hear).map_err(|error| error.to_string())?;
        let supply = Arc::downgrade(self);
        let work = move || followed(&supply, &woken_by, &|| drop(crate::reload::reload(&backend)));
        std::thread::Builder::new().name("shared-content".into()).spawn(work).map_err(|error| error.to_string())?;
        Ok(Some(Keeping { _listener: listener, supply: Arc::clone(self) }))
    }
}

#[derive(Debug)]
pub struct Keeping {
    _listener: Option<database::Listener>,
    supply: Arc<Supply>,
}

impl Drop for Keeping {
    fn drop(&mut self) {
        *self.supply.wake.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn followed(supply: &Weak<Supply>, woken_by: &Receiver<()>, reload: &dyn Fn()) {
    loop {
        let wait = if behind().is_some() { every().min(BEHIND_AGAIN) } else { every() };
        match woken_by.recv_timeout(wait) {
            Ok(()) => while woken_by.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(supply) = supply.upgrade() else { return };
        if let Err(error) = supply.turn(reload) {
            tracing::error!(%error, "this server did not take the shared content; what it has stays");
        }
    }
}

pub struct Deployed {
    pub kept: Kept,
    database: Option<database::Database>,
}

impl std::fmt::Debug for Deployed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deployed").field("kept", &self.kept).finish_non_exhaustive()
    }
}

impl Deployed {
    pub fn tell(&self) -> Result<(), String> {
        self.database.as_ref().map_or(Ok(()), packages::tell)
    }
}

pub fn deployed(data: &Path) -> Result<Option<Deployed>, String> {
    if brand::storage::CONNECTOR.trim().is_empty() {
        return Ok(None);
    }
    let providers = connectors::providers::all();
    let objects = crate::storage::configured(data, &providers)?;
    let external = crate::database_runtime::configured_database();
    let database = external.then(|| crate::database_runtime::connect(&providers, "store")).transpose()?;
    Ok(Some(Deployed { kept: Kept::on(objects), database }))
}

#[cfg(test)]
#[path = "supply_tests.rs"]
mod tests;
