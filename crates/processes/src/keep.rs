use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SUFFIX: &str = ".downloads";
const LOCK: &str = ".lock";
const NOTE: &str = ".note.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub busy: bool,
    pub received: u64,
    pub total: Option<u64>,
    pub reason: Option<String>,
}

pub(crate) struct Held {
    folder: PathBuf,
    total: Option<u64>,
    _lock: File,
}

pub(crate) fn folder(home: &Path) -> PathBuf {
    let name = home.file_name().unwrap_or_default().to_string_lossy();
    home.with_file_name(format!(".{name}{SUFFIX}"))
}

pub(crate) fn name_of(entry: &str) -> Option<&str> {
    entry.strip_prefix('.')?.strip_suffix(SUFFIX).filter(|name| !name.is_empty())
}

pub(crate) fn discard(folder: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot remove {}: {error}", folder.display())),
        _ => Ok(()),
    }
}

pub(crate) fn found(folder: &Path) -> Option<Kept> {
    if !folder.is_dir() {
        return None;
    }
    let busy = File::open(folder.join(LOCK)).is_ok_and(|lock| matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock)));
    let note: Note = std::fs::read(folder.join(NOTE)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let mut files = Vec::new();
    super::steps::files_in(folder, folder, &mut files);
    let received = files.iter().filter(|(name, _)| !name.starts_with('.')).map(|(_, bytes)| bytes).sum();
    Some(Kept { busy, received, total: note.total, reason: note.reason })
}

fn noted(folder: &Path, note: &Note) {
    let written = serde_json::to_vec(note).map_err(std::io::Error::other).and_then(|text| std::fs::write(folder.join(NOTE), text));
    if let Err(error) = written {
        tracing::warn!(%error, "an install's state could not be kept");
    }
}

fn leftovers(folder: &Path) {
    let Some((parent, name)) = folder.parent().zip(folder.file_name().and_then(|name| name_of(name.to_str()?))) else { return };
    let staged = [format!(".{name}.partial-"), format!(".{name}.replaced-")];
    let Ok(entries) = std::fs::read_dir(parent) else { return };
    let left = |entry: &std::fs::DirEntry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        staged.iter().any(|prefix| name.starts_with(prefix))
    };
    for entry in entries.flatten().filter(left) {
        let _ = std::fs::remove_dir_all(entry.path());
    }
}

impl Held {
    pub(crate) fn take(folder: &Path, total: Option<u64>) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("cannot use {}: {error}", folder.display());
        std::fs::create_dir_all(folder).map_err(failed)?;
        let lock = OpenOptions::new().create(true).append(true).open(folder.join(LOCK)).map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err("another program is already installing it".into()),
            Err(TryLockError::Error(error)) => return Err(failed(error)),
        }
        leftovers(folder);
        noted(folder, &Note { total, reason: None });
        Ok(Self { folder: folder.to_owned(), total, _lock: lock })
    }

    pub(crate) fn ended(self, reason: Option<&String>) {
        noted(&self.folder, &Note { total: self.total, reason: reason.cloned() });
    }
}
