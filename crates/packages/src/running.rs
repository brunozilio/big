use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use content::generation::{self, Generation};

use crate::{Edits, Pinned};

pub fn editable() -> Option<PathBuf> {
    content::folder().and_then(|_| content::editing_root())
}

pub fn share_edits(edits: &Arc<Edits>) {
    content::keep_edits(Arc::clone(edits) as Arc<dyn content::Shelf>);
}

pub fn share_pins(pins: Pinned) {
    generation::keep_pins(Arc::new(pins));
}

static BEHIND: RwLock<Option<String>> = RwLock::new(None);

pub fn behind() -> Option<String> {
    BEHIND.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn set_behind(why: Option<String>) {
    *BEHIND.write().unwrap_or_else(PoisonError::into_inner) = why;
}

pub fn running() -> Option<Generation> {
    generation::current()
}

pub fn run(packages: u64, installed: &str, edits: i64) {
    let text = format!("{:016x} {installed} {edits}", content::hash());
    let print = platform::crypto::hex(&platform::crypto::sha256(text.as_bytes()));
    generation::loaded(Generation { packages, edits, print });
}

pub fn asked_by(ask: Arc<dyn Fn() + Send + Sync>) {
    generation::asked_by(ask);
}
