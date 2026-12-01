use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub text: Option<String>,
    pub seen: Option<i64>,
}

impl Edit {
    pub fn of(path: &str, text: Option<&str>) -> Edit {
        Edit { path: path.to_owned(), text: text.map(str::to_owned), seen: None }
    }

    #[must_use]
    pub fn seen(mut self, revision: Option<i64>) -> Edit {
        self.seen = revision;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Overtaken,
    Failed(String),
}

impl Refused {
    pub(crate) fn into_io(self) -> std::io::Error {
        match self {
            Refused::Overtaken => std::io::Error::other("someone else changed it meanwhile"),
            Refused::Failed(why) => std::io::Error::other(why),
        }
    }
}

pub trait Shelf: Send + Sync {
    fn change(&self, edits: &[Edit], by: &str) -> Result<(), Refused>;
    fn revision(&self, path: &str) -> i64;
}

static KEPT: RwLock<Option<Arc<dyn Shelf>>> = RwLock::new(None);

pub fn keep_edits(shelf: Arc<dyn Shelf>) {
    *KEPT.write().unwrap_or_else(PoisonError::into_inner) = Some(shelf);
}

pub(crate) fn kept() -> Option<Arc<dyn Shelf>> {
    KEPT.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn edited_in(root: &Path) -> Vec<String> {
    let shipped = super::paths();
    let tops: BTreeSet<&str> = shipped.iter().filter_map(|path| path.split_once('/').map(|(top, _)| top)).collect();
    let mut found = Vec::new();
    for top in tops {
        super::modules::walk(root, &root.join(top), &mut found);
    }
    found.retain(|path| super::edit::origin_in(root, path, false) != super::Origin::Shipped && changed(root, path));
    found.sort();
    found
}

fn changed(root: &Path, path: &str) -> bool {
    let on_disk = super::override_path(root, path).and_then(|file| std::fs::read(file).ok());
    on_disk.is_some_and(|bytes| !super::install::untouched(root, path, &bytes))
}
