use std::path::{Component, Path, PathBuf};

use domain::SessionId;
use domain::legacy::LEGACY_OWNER_TAG;
use sha2::{Digest, Sha256};

pub fn scoped_id(cwd: &Path, id: &SessionId) -> SessionId {
    named_by(&resolved(cwd), id)
}

pub(super) fn scoped_as_written(cwd: &Path, id: &SessionId) -> SessionId {
    named_by(cwd, id)
}

fn named_by(cwd: &Path, id: &SessionId) -> SessionId {
    let scope = (LEGACY_OWNER_TAG, cwd.to_string_lossy(), id);
    let bytes = serde_json::to_vec(&scope).unwrap_or_else(|_| format!("{scope:?}").into_bytes());
    SessionId(format!("{:x}", Sha256::digest(bytes)))
}

fn resolved(cwd: &Path) -> PathBuf {
    let standing = cwd.ancestors().find_map(|ancestor| {
        let there = ancestor.canonicalize().ok()?;
        let rest = cwd.strip_prefix(ancestor).ok()?;
        Some(if rest.as_os_str().is_empty() { there } else { there.join(rest) })
    });
    standing.unwrap_or_else(|| cwd.to_path_buf())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    roots: Vec<(String, PathBuf)>,
}

const ROOTED: char = ':';

impl Places {
    #[must_use]
    pub fn under(mut self, name: &str, root: &Path) -> Self {
        if root.components().any(|part| matches!(part, Component::Normal(_))) {
            self.roots.push((name.to_owned(), resolved(root)));
        }
        self
    }

    #[must_use]
    pub fn first(mut self, name: &str, root: &Path) -> Self {
        let rest = std::mem::take(&mut self.roots);
        let mut own = Self::default().under(name, root);
        own.roots.extend(rest);
        own
    }

    pub fn key(&self, folder: &Path) -> String {
        let folder = resolved(folder);
        for (name, root) in &self.roots {
            if let Ok(rest) = folder.strip_prefix(root) {
                return format!("{name}{ROOTED}{}", rest.to_string_lossy());
            }
        }
        folder.to_string_lossy().into_owned()
    }

    pub fn folder(&self, key: &str) -> PathBuf {
        let rooted = key.split_once(ROOTED).and_then(|(name, rest)| {
            let (_, root) = self.roots.iter().find(|(known, _)| known == name)?;
            Some(if rest.is_empty() { root.clone() } else { root.join(rest) })
        });
        rooted.unwrap_or_else(|| PathBuf::from(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_keeps_the_id_it_was_saved_under() {
        let dir = std::env::temp_dir();
        let id = SessionId("s".into());
        let canonical = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        let saved = serde_json::to_vec(&("LocalOwner", &canonical, &id)).unwrap_or_default();
        let expected = SessionId(format!("{:x}", Sha256::digest(saved)));
        assert_eq!(scoped_id(&dir, &id), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_session_keeps_its_id_after_its_folder_is_gone() {
        let base = tempfile::tempdir().expect("dir");
        std::fs::create_dir(base.path().join("real")).expect("real");
        std::os::unix::fs::symlink(base.path().join("real"), base.path().join("link")).expect("link");
        let folder = base.path().join("link").join("work");
        std::fs::create_dir(&folder).expect("work");
        let id = SessionId("s".into());
        let before = scoped_id(&folder, &id);
        std::fs::remove_dir(&folder).expect("gone");
        assert_eq!(scoped_id(&folder, &id), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_whose_name_is_not_utf8_still_has_a_session() {
        use std::os::unix::ffi::OsStrExt;
        let odd = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/odd-\xff"));
        let id = SessionId("s".into());
        assert_eq!(scoped_id(&odd, &id), scoped_id(&odd, &id));
    }

    #[test]
    fn a_place_has_the_same_key_on_two_servers_whose_data_is_elsewhere() {
        let here = Places::default().under("data", Path::new("/srv/one/data"));
        let there = Places::default().under("data", Path::new("/opt/two"));
        let key = here.key(Path::new("/srv/one/data/worktrees/item-1"));
        assert_eq!(key, "data:worktrees/item-1");
        assert_eq!(there.folder(&key), PathBuf::from("/opt/two/worktrees/item-1"));
        assert_eq!(here.key(Path::new("/elsewhere/repo")), "/elsewhere/repo");
        assert_eq!(here.folder("/elsewhere/repo"), PathBuf::from("/elsewhere/repo"));
        assert_eq!(there.folder(&here.key(Path::new("/srv/one/data"))), PathBuf::from("/opt/two"));
    }

    #[test]
    fn a_root_that_is_the_whole_disk_names_nothing() {
        assert_eq!(Places::default().under("data", Path::new("/")).key(Path::new("/never-there/x")), "/never-there/x");
    }
}
