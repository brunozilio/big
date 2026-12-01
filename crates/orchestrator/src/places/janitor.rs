use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use domain::workflow::ItemId;
use objects::Key;
use store::WorkPlace;

use super::names::{self, SPACE};
use super::{claims, keep, locked, open};
use crate::git;
use crate::shared::Shared;

const CLAIM: &str = "places-sweep";
const PAGE: u32 = 500;
const ORPHAN: Duration = Duration::from_secs(86_400);
const LEFTOVER: Duration = Duration::from_secs(86_400);
const TEMPORARY: Duration = Duration::from_secs(7 * 86_400);

pub async fn sweeping(shared: Arc<Shared>, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        swept(&shared).await;
    }
}

pub async fn swept(shared: &Arc<Shared>) {
    let here = Arc::clone(shared);
    if let Err(error) = tokio::task::spawn_blocking(move || tidy(&here)).await {
        tracing::warn!(%error, "the folders of this server could not be looked at");
    }
    let forgetting = Arc::clone(shared);
    let work = async move {
        let _ = tokio::task::spawn_blocking(move || forget(&forgetting)).await;
    };
    sync::alone(&shared.store, shared.config.servers.as_ref(), CLAIM, work).await;
}

pub fn age(path: &Path) -> Option<Duration> {
    let modified = std::fs::symlink_metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

fn size(folder: &Path) -> u64 {
    let mut total = 0;
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(at) = waiting.pop() {
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let Ok(found) = entry.metadata() else { continue };
            if found.is_dir() {
                waiting.push(entry.path());
            } else {
                total += found.len();
            }
        }
    }
    total
}

pub fn folders(root: &Path) -> Vec<PathBuf> {
    let listed = std::fs::read_dir(root).into_iter().flatten().flatten();
    listed.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path()).collect()
}

fn saved(shared: &Shared, row: &WorkPlace, folder: &Path) -> bool {
    let Some(note) = names::note(&shared.config.data, &row.place) else { return false };
    let kept = note.number > 0 && note.number <= row.number && row.work.unsaved.is_none();
    (kept || note.aside) && !note.bringing && keep::looked(shared, folder).is_ok_and(|seen| seen.manifest.fingerprint == note.fingerprint)
}

fn ended(shared: &Shared, row: &WorkPlace) -> bool {
    if row.item.is_empty() {
        return true;
    }
    match shared.store.item(&ItemId::from(row.item.as_str())) {
        Ok(found) => found.is_none_or(|item| item.is_ended()),
        Err(error) => {
            tracing::warn!(%error, item = row.item, "an item could not be read; its folders stay");
            false
        }
    }
}

struct Local {
    row: WorkPlace,
    folder: PathBuf,
    idle: Duration,
}

fn local(shared: &Shared) -> Vec<Local> {
    let data = &shared.config.data;
    let now = crate::shared::now_ms();
    let rows = shared.store.work_places().unwrap_or_default();
    let mut found: Vec<Local> = rows
        .into_iter()
        .filter_map(|row| {
            let folder = names::path(data, &row.place);
            let idle = Duration::from_millis(u64::try_from(now.saturating_sub(row.at)).unwrap_or(0));
            folder.is_dir().then_some(Local { row, folder, idle })
        })
        .collect();
    found.sort_by_key(|local| std::cmp::Reverse(local.idle));
    found
}

fn in_use(shared: &Shared, local: &Local) -> bool {
    shared.places.holds(&local.row.place)
        || (local.row.place.starts_with(names::WORKSPACES)
            && git::run(&local.folder, &["worktree", "list", "--porcelain"])
                .is_some_and(|listed| listed.lines().filter(|line| line.starts_with("worktree ")).count() > 1))
}

fn drop_local(shared: &Shared, local: &Local) -> bool {
    let slot = shared.places.slot(&local.row.place);
    let Ok(held) = slot.try_lock() else { return false };
    if held.is_some() || in_use(shared, local) || !saved(shared, &local.row, &local.folder) {
        return false;
    }
    let Some(_apart) = claims::apart(shared, &local.row.place) else { return false };
    let now = shared.store.work_place(&local.row.place).ok().flatten();
    if now.is_none_or(|row| row.epoch != local.row.epoch || row.number != local.row.number) {
        return false;
    }
    match open::removed(&local.folder) {
        Ok(()) => {
            names::forget_note(&shared.config.data, &local.row.place);
            tracing::info!(place = local.row.place, "a folder that is saved was removed from this server");
            true
        }
        Err(error) => {
            tracing::warn!(%error, place = local.row.place, "a folder could not be removed from this server");
            false
        }
    }
}

pub fn let_go(shared: &Shared, names_of: &BTreeSet<String>) {
    for local in local(shared).into_iter().filter(|local| names_of.contains(&local.row.place)) {
        drop_local(shared, &local);
    }
}

fn clones(shared: &Shared) -> Vec<(PathBuf, Duration)> {
    let mut found: Vec<(PathBuf, Duration)> = folders(&shared.config.data.join(names::WORKSPACES))
        .iter()
        .flat_map(|owner| folders(owner))
        .filter(|folder| workspaces::is_repository(folder))
        .filter_map(|folder| {
            let used = age(&folder.join(".git"))?.min(age(&folder.join(".git/worktrees")).unwrap_or(Duration::MAX));
            Some((folder, used))
        })
        .collect();
    found.sort_by_key(|(_, idle)| std::cmp::Reverse(*idle));
    found
}

fn drop_clone(shared: &Shared, folder: &Path) -> bool {
    let Some(name) = names::named(&shared.config.data, folder) else { return false };
    let slot = shared.places.slot(&name);
    let Ok(held) = slot.try_lock() else { return false };
    let listed = git::run(folder, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let alone = listed.lines().filter(|line| line.starts_with("worktree ")).count() == 1;
    if held.is_some() || shared.places.holds(&name) || !alone {
        return false;
    }
    let Some(_apart) = claims::apart(shared, &name) else { return false };
    let nothing_of_its_own = keep::looked(shared, folder).is_ok_and(|seen| seen.pristine())
        && git::run(folder, &["rev-list", "--max-count=1", "--branches", "--not", "--remotes"]).is_some_and(|tip| tip.is_empty());
    nothing_of_its_own && taken_away(folder)
}

fn taken_away(folder: &Path) -> bool {
    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let away = folder.with_file_name(format!(".{name}.cloning-{}", uuid::Uuid::new_v4().simple()));
    if std::fs::rename(folder, &away).is_err() {
        return false;
    }
    if folders(&away.join(".git").join("worktrees")).is_empty() {
        return std::fs::remove_dir_all(&away).is_ok();
    }
    if let Err(error) = std::fs::rename(&away, folder) {
        tracing::warn!(%error, "a clone that is in use could not be put back");
    }
    false
}

fn used(data: &Path) -> u64 {
    [names::WORKTREES, names::SCRATCH, names::WORKSPACES].iter().map(|root| size(&data.join(root))).sum()
}

fn tidy(shared: &Shared) {
    let data = &shared.config.data;
    leftovers(data);
    super::aside::forget_parked(data, shared.config.places.keep);
    let settings = &shared.config.places;
    for local in local(shared) {
        if local.idle > settings.idle || (ended(shared, &local.row) && local.idle > LEFTOVER.min(settings.idle)) {
            drop_local(shared, &local);
        }
    }
    for (folder, idle) in clones(shared) {
        if idle > settings.idle.saturating_mul(7) {
            drop_clone(shared, &folder);
        }
    }
    let Some(most) = settings.disk else { return };
    let mut taken = used(data);
    for local in local(shared) {
        if taken <= most {
            return;
        }
        let freed = size(&local.folder);
        if drop_local(shared, &local) {
            taken = taken.saturating_sub(freed);
        }
    }
    for (folder, _) in clones(shared) {
        if taken <= most {
            return;
        }
        let freed = size(&folder);
        if drop_clone(shared, &folder) {
            taken = taken.saturating_sub(freed);
        }
    }
    if taken > most {
        tracing::warn!(taken, most, "the folders of this server are over the limit and none can be removed safely");
    }
}

fn leftovers(data: &Path) {
    for folder in folders(&names::room(data)) {
        if age(&folder).is_some_and(|age| age > LEFTOVER) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
    for owner in folders(&data.join(names::WORKSPACES)) {
        for folder in folders(&owner) {
            let half = folder.file_name().is_some_and(|name| name.to_string_lossy().contains(".cloning-"));
            if half && age(&folder).is_some_and(|age| age > LEFTOVER) {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }
    let Some(homes) = platform::confine::homes() else { return };
    for home in folders(&homes) {
        for entry in std::fs::read_dir(home.join("tmp")).into_iter().flatten().flatten() {
            let path = entry.path();
            if age(&path).is_some_and(|age| age > TEMPORARY) {
                let _ = if path.is_dir() && !path.is_symlink() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
            }
        }
    }
}

fn over(shared: &Shared, row: &WorkPlace) -> bool {
    let idle = crate::shared::now_ms().saturating_sub(row.at);
    let kept = i64::try_from(shared.config.places.keep.as_millis()).unwrap_or(i64::MAX);
    idle > kept && !row.item.is_empty() && ended(shared, row)
}

fn forget(shared: &Shared) {
    if let Err(error) = shared.store.forget_claims(super::presence::DISK, LEFTOVER) {
        tracing::warn!(%error, "the disks of servers that are gone could not be forgotten");
    }
    let Ok(rows) = shared.store.work_places() else { return };
    let mut kept = BTreeSet::new();
    for row in rows {
        if over(shared, &row) && shared.store.forget_work_place(&row).unwrap_or(false) {
            keep::forget_object(shared, row.work.object.as_deref());
            locked(&shared.places.unsaved).remove(&row.place);
            continue;
        }
        kept.extend(row.work.object);
    }
    orphans(shared, &kept);
}

fn orphans(shared: &Shared, kept: &BTreeSet<String>) {
    let objects = &shared.config.objects;
    let moment = |age: Duration| crate::shared::now_ms() - i64::try_from(age.as_millis()).unwrap_or(i64::MAX);
    let (orphan, superseded) = (moment(ORPHAN), moment(shared.config.places.keep));
    let mut cursor: Option<String> = None;
    loop {
        let page = match objects.now().list(&format!("{SPACE}/"), cursor.as_deref(), PAGE) {
            Ok(page) => page,
            Err(error) => {
                tracing::warn!(%error, "the saved folders could not be listed");
                return;
            }
        };
        for found in page.objects {
            let aside = found.key.rsplit('/').next().is_some_and(|name| name.starts_with(names::SUPERSEDED));
            let old = found.modified < if aside { superseded } else { orphan };
            if old && !kept.contains(&found.key)
                && let Ok(key) = Key::new(found.key)
            {
                let _ = objects.now().delete(&key);
            }
        }
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => return,
        }
    }
}
