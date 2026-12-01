use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use objects::Key;

use super::keep::{self, Unkept};
use super::names::{self, Note, SPACE, SUPERSEDED};
use super::{janitor, locked, open};
use crate::git;
use crate::shared::Shared;

const MOST: usize = 3;
const PAGE: u32 = 200;
const PARKED: &str = "set-aside";

fn trimmed(shared: &Shared, place: &str, newest: &Key) {
    let prefix = format!("{SPACE}/{}/{SUPERSEDED}", names::digest(place));
    let page = match shared.config.objects.now().list(&prefix, None, PAGE) {
        Ok(page) => page,
        Err(error) => {
            tracing::warn!(%error, "what was set aside could not be listed");
            return;
        }
    };
    let mut older: Vec<_> = page.objects.into_iter().filter(|found| found.key != newest.as_str()).collect();
    older.sort_by_key(|found| std::cmp::Reverse(found.modified));
    for found in older.into_iter().skip(MOST - 1) {
        keep::forget_object(shared, Some(&found.key));
    }
}

pub fn put(shared: &Shared, place: &str, folder: &Path) -> Result<(), Unkept> {
    let seen = keep::looked(shared, folder).map_err(|problem| Unkept::of(&problem))?;
    let fingerprint = seen.manifest.fingerprint.clone();
    let note = names::note(&shared.config.data, place).unwrap_or_default();
    if note.fingerprint == fingerprint && !note.bringing {
        return Ok(());
    }
    let name = format!("{SUPERSEDED}-{}", uuid::Uuid::new_v4().simple());
    let key = keep::key(place, &name).map_err(|error| Unkept::Now(error.to_string()))?;
    let sent = keep::sent(shared, seen, key)?;
    tracing::warn!(place, object = %sent.key, "what another server overtook was set aside in the storage");
    trimmed(shared, place, &sent.key);
    let note = Note { place: place.to_owned(), number: -1, fingerprint, aside: true, ..Note::default() };
    names::keep_note(&shared.config.data, &note).map_err(|error| Unkept::Now(error.to_string()))
}

pub fn overtaken(shared: &Shared, place: &str, folder: &Path) {
    if !folder.is_dir() {
        return;
    }
    match put(shared, place, folder) {
        Ok(()) => {}
        Err(Unkept::Lasting(why)) => {
            tracing::warn!(place, why, "what another server overtook cannot be set aside and stays on this disk");
        }
        Err(Unkept::Now(_) | Unkept::Overtaken) => {
            locked(&shared.places.behind).insert(place.to_owned());
        }
    }
}

pub fn behind(shared: &Shared) {
    let waiting = std::mem::take(&mut *locked(&shared.places.behind));
    let Ok(disk) = names::disk(&shared.config.data) else { return };
    for place in waiting {
        let slot = shared.places.slot(&place);
        let Ok(held) = slot.try_lock() else {
            locked(&shared.places.behind).insert(place);
            continue;
        };
        let elsewhere = matches!(shared.store.work_place(&place), Ok(Some(row)) if row.disk != disk);
        if held.is_none() && elsewhere {
            overtaken(shared, &place, &names::path(&shared.config.data, &place));
        }
    }
}

pub fn own(place: &str) -> bool {
    [names::WORKTREES, names::SCRATCH].iter().any(|root| place.starts_with(&format!("{root}/")))
}

fn park(shared: &Shared, place: &str, folder: &Path) -> std::io::Result<PathBuf> {
    let room = shared.config.data.join(PARKED);
    platform::confine::passable_dir(&room)?;
    let to = room.join(format!("{}-{}", names::digest(place), uuid::Uuid::new_v4().simple()));
    if folder.join(".git").is_file() {
        if let Some(head) = git::head(folder) {
            git::attempt(folder, &["update-ref", "--no-deref", "HEAD", &head])?;
        }
        let repository = git::run(folder, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let repository = repository.map(PathBuf::from).and_then(|common| common.parent().map(Path::to_path_buf));
        let repository = repository.ok_or_else(|| std::io::Error::other("the repository of the folder is gone"))?;
        let (from, into) = (folder.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
        git::attempt(&repository, &["worktree", "move", "--force", &from, &into])?;
    } else {
        std::fs::rename(folder, &to)?;
    }
    Ok(to)
}

pub fn parked(shared: &Arc<Shared>, place: &str, folder: &Path, why: &str) -> Result<(), String> {
    let to = park(shared, place, folder).map_err(|error| format!("{why}; {error}"))?;
    names::forget_note(&shared.config.data, place);
    tracing::warn!(place, why, folder = %to.display(), "what another server overtook was moved away on this disk");
    Ok(())
}

pub fn forget_parked(data: &Path, kept: Duration) {
    for folder in janitor::folders(&data.join(PARKED)) {
        if janitor::age(&folder).is_some_and(|age| age > kept)
            && let Err(error) = open::removed(&folder)
        {
            tracing::warn!(%error, "what was moved away could not be removed");
        }
    }
}
