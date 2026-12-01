use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::folder::{Folder, INTERNAL};
use crate::storage::Backend;
use crate::{Failure, Key, Objects, Result, Spool};

const CACHE: &str = "cache";

impl Objects {
    pub fn local_root(&self, space: &str) -> PathBuf {
        match &self.backend {
            Backend::Folder(_) => self.data.join(space),
            Backend::Remote(_) => self.cache().join(space),
        }
    }

    pub(crate) fn cache(&self) -> PathBuf {
        self.data.join(INTERNAL).join(CACHE)
    }

    pub fn restored(&self, path: &Path, space: &str) -> Option<PathBuf> {
        if path.exists() {
            return Some(path.to_path_buf());
        }
        let key = Key::in_path(path, space)?;
        self.now().local(&key).ok().flatten()
    }

    pub fn forget_unused(&self, spaces: &[&str], unused_for: Duration) -> usize {
        let Some(moment) = SystemTime::now().checked_sub(unused_for) else { return 0 };
        let cache = Folder::new(self.cache());
        crate::spool::forget_older(&self.here.internal().join("spool"), moment);
        spaces.iter().map(|space| cache.unused_since(space, moment).unwrap_or(0)).sum()
    }
}

pub(crate) async fn local(objects: &Objects, key: &Key) -> Result<Option<PathBuf>> {
    let kept = match &objects.backend {
        Backend::Folder(folder) => {
            let path = folder.path(key);
            return Ok(path.is_file().then_some(path));
        }
        Backend::Remote(_) => key.within(&objects.cache()),
    };
    if kept.is_file() {
        touched(&kept);
        return Ok(Some(kept));
    }
    Ok(fetched(objects, key, &kept).await?.then_some(kept))
}

fn touched(path: &Path) {
    let now = std::fs::FileTimes::new().set_modified(SystemTime::now());
    if let Ok(file) = std::fs::File::options().append(true).open(path) {
        let _ = file.set_times(now);
    }
}

pub(crate) async fn fetched(objects: &Objects, key: &Key, to: &Path) -> Result<bool> {
    let Some(mut got) = objects.get(key, None).await? else { return Ok(false) };
    let folder = to.parent().ok_or_else(|| Failure::permanent("the copy has no folder"))?.to_path_buf();
    platform::confine::dirs_like_ancestor(&folder)?;
    let mut spool = Spool::within(&folder)?;
    while let Some(chunk) = got.body.next().await {
        spool.write(&chunk?)?;
    }
    if spool.size() != got.meta.size {
        return Err(Failure::transient("the copy stopped halfway"));
    }
    let spooled = spool.finish()?;
    spooled.path.persist(to).map_err(|error| Failure::from(error.error))?;
    Ok(true)
}
