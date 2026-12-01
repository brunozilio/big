use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use crate::folder::Folder;
use crate::{Body, Failure, Key, Page, Reference, Remote, Result, Span, Spool, Spooled};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub size: u64,
    pub content_type: String,
    pub sha256: Option<String>,
    pub modified: i64,
}

#[derive(Debug)]
pub struct Got {
    pub meta: Meta,
    pub span: Option<Span>,
    pub body: Body,
}

#[derive(Debug)]
pub enum Source {
    Bytes(Vec<u8>),
    Spooled(Spooled),
}

impl From<Vec<u8>> for Source {
    fn from(bytes: Vec<u8>) -> Source {
        Source::Bytes(bytes)
    }
}

impl From<Spooled> for Source {
    fn from(spooled: Spooled) -> Source {
        Source::Spooled(spooled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put {
    pub content_type: String,
    pub absent: bool,
}

impl Put {
    pub fn of(content_type: impl Into<String>) -> Put {
        Put { content_type: content_type.into(), absent: false }
    }

    #[must_use]
    pub fn if_absent(mut self) -> Put {
        self.absent = true;
        self
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Backend {
    Folder(Folder),
    Remote(Arc<Remote>),
}

#[derive(Debug, Clone)]
pub struct Objects {
    pub(crate) backend: Backend,
    pub(crate) here: Folder,
    pub(crate) data: PathBuf,
}

#[derive(Debug)]
pub struct Blocking<'a>(&'a Objects);

static INSTALLED: RwLock<Option<Objects>> = RwLock::new(None);

pub fn install(objects: Objects) {
    if let Ok(mut kept) = INSTALLED.write() {
        *kept = Some(objects);
    }
}

pub fn installed() -> Option<Objects> {
    INSTALLED.read().ok().and_then(|kept| kept.clone())
}

pub(crate) fn runtime() -> &'static tokio::runtime::Handle {
    static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    let made = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).thread_name("objects").enable_all().build().ok()
    });
    match made {
        Some(runtime) => runtime.handle(),
        None => unreachable!("the storage threads could not start"),
    }
}

async fn joined<T: Send + 'static>(work: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    runtime().spawn(work).await.map_err(Failure::permanent)?
}

async fn on_disk<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    runtime().spawn_blocking(work).await.map_err(Failure::permanent)?
}

fn waited<T: Send + 'static>(work: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    let (sender, answer) = std::sync::mpsc::channel();
    runtime().spawn(async move {
        let _ = sender.send(work.await);
    });
    answer.recv().map_err(|_| Failure::permanent("the storage stopped answering"))?
}

impl Objects {
    pub fn folder(data: impl Into<PathBuf>) -> Objects {
        let data = data.into();
        let here = Folder::new(data.clone());
        Objects { backend: Backend::Folder(here.clone()), here, data }
    }

    pub fn remote(data: impl Into<PathBuf>, remote: Remote) -> Objects {
        let data = data.into();
        Objects { backend: Backend::Remote(Arc::new(remote)), here: Folder::new(data.clone()), data }
    }

    pub fn shared(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
    }

    pub fn now(&self) -> Blocking<'_> {
        Blocking(self)
    }

    pub fn spool(&self) -> Result<Spool> {
        self.here.spool()
    }

    pub async fn put(&self, key: &Key, source: impl Into<Source>, put: Put) -> Result<Meta> {
        let (key, source) = (key.clone(), source.into());
        match self.backend.clone() {
            Backend::Folder(folder) => on_disk(move || folder.put(&key, source, &put)).await,
            Backend::Remote(remote) => joined(async move { remote.put(&key, source, put).await }).await,
        }
    }

    pub async fn head(&self, key: &Key) -> Result<Option<Meta>> {
        let key = key.clone();
        let found = match self.backend.clone() {
            Backend::Folder(folder) => on_disk(move || folder.head(&key)).await,
            Backend::Remote(remote) => joined(async move { remote.head(&key).await }).await,
        };
        absent(found)
    }

    pub async fn get(&self, key: &Key, span: Option<Span>) -> Result<Option<Got>> {
        let key = key.clone();
        let found = match self.backend.clone() {
            Backend::Folder(folder) => on_disk(move || folder.get(&key, span)).await,
            Backend::Remote(remote) => joined(async move { remote.get(&key, span).await }).await,
        };
        absent(found)
    }

    pub async fn read(&self, key: &Key, most: u64) -> Result<Option<Vec<u8>>> {
        match self.get(key, None).await? {
            Some(got) => got.body.collected(most).await.map(Some),
            None => Ok(None),
        }
    }

    pub async fn delete(&self, key: &Key) -> Result<bool> {
        let key = key.clone();
        match self.backend.clone() {
            Backend::Folder(folder) => on_disk(move || folder.delete(&key)).await,
            Backend::Remote(remote) => joined(async move { remote.delete(&key).await }).await,
        }
    }

    pub async fn list(&self, prefix: &str, cursor: Option<&str>, limit: u32) -> Result<Page> {
        Key::new(format!("{prefix}x"))?;
        let (prefix, cursor) = (prefix.to_owned(), cursor.map(str::to_owned));
        match self.backend.clone() {
            Backend::Folder(folder) => on_disk(move || folder.list(&prefix, cursor.as_deref(), limit)).await,
            Backend::Remote(remote) => {
                joined(async move { remote.list(&prefix, cursor.as_deref(), limit).await }).await
            }
        }
    }

    pub async fn first(&self, prefix: &str) -> Result<Option<Key>> {
        let page = self.list(prefix, None, 1).await?;
        Ok(page.objects.into_iter().find_map(|listed| Key::new(listed.key).ok()))
    }

    pub async fn local(&self, key: &Key) -> Result<Option<PathBuf>> {
        crate::local::local(self, key).await
    }

    pub async fn referred(&self, reference: &Reference) -> Result<Option<PathBuf>> {
        self.local(&reference.0).await
    }
}

fn absent<T>(found: Result<T>) -> Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(Failure::Missing) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Blocking<'_> {
    fn on<T: Send + 'static, F: Future<Output = Result<T>> + Send + 'static>(
        &self,
        work: impl FnOnce(Objects) -> F,
    ) -> Result<T> {
        waited(work(self.0.clone()))
    }

    pub fn put(&self, key: &Key, source: impl Into<Source>, put: Put) -> Result<Meta> {
        let (key, source) = (key.clone(), source.into());
        self.on(|objects| async move { objects.put(&key, source, put).await })
    }

    pub fn head(&self, key: &Key) -> Result<Option<Meta>> {
        let key = key.clone();
        self.on(|objects| async move { objects.head(&key).await })
    }

    pub fn read(&self, key: &Key, most: u64) -> Result<Option<Vec<u8>>> {
        let key = key.clone();
        self.on(move |objects| async move { objects.read(&key, most).await })
    }

    pub fn delete(&self, key: &Key) -> Result<bool> {
        let key = key.clone();
        self.on(|objects| async move { objects.delete(&key).await })
    }

    pub fn list(&self, prefix: &str, cursor: Option<&str>, limit: u32) -> Result<Page> {
        let (prefix, cursor) = (prefix.to_owned(), cursor.map(str::to_owned));
        self.on(move |objects| async move { objects.list(&prefix, cursor.as_deref(), limit).await })
    }

    pub fn first(&self, prefix: &str) -> Result<Option<Key>> {
        let prefix = prefix.to_owned();
        self.on(|objects| async move { objects.first(&prefix).await })
    }

    pub fn local(&self, key: &Key) -> Result<Option<PathBuf>> {
        let key = key.clone();
        self.on(|objects| async move { objects.local(&key).await })
    }

    pub fn fetch(&self, key: &Key, to: &Path) -> Result<bool> {
        let (key, to) = (key.clone(), to.to_path_buf());
        self.on(|objects| async move { crate::local::fetched(&objects, &key, &to).await })
    }
}
