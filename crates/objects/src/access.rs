use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::folder::INTERNAL;
use crate::{Key, Objects};

pub trait Access: Send + Sync + std::fmt::Debug {
    fn may_read(&self, key: &Key, owner: Option<&str>) -> Result<bool, String>;
}

impl Objects {
    #[must_use]
    pub fn guarded(mut self, access: Arc<dyn Access>) -> Objects {
        self.access = Some(access);
        self
    }

    pub fn allows(&self, key: &Key, owner: Option<&str>) -> bool {
        let Some(access) = &self.access else { return true };
        match access.may_read(key, owner) {
            Ok(allowed) => allowed,
            Err(error) => {
                tracing::warn!(%error, "whether a kept file may be read is unknown, so it is not");
                false
            }
        }
    }

    fn roots(&self) -> [PathBuf; 2] {
        [self.data.clone(), self.data.join(INTERNAL).join("cache")]
    }

    pub fn key_here(&self, path: &Path, spaces: &[&str]) -> Option<Key> {
        let real = path.canonicalize().ok()?;
        let named = |space: &&&str| real.iter().any(|part| part == std::ffi::OsStr::new(**space));
        let space = spaces.iter().find(named)?;
        self.roots().iter().find_map(|root| {
            let inner = real.strip_prefix(root.canonicalize().ok()?).ok()?;
            let key = Key::new(inner.iter().map(|part| part.to_str()).collect::<Option<Vec<&str>>>()?.join("/")).ok()?;
            (key.space() == *space).then_some(key)
        })
    }

    pub fn refuses(&self, path: &Path, spaces: &[&str], owner: Option<&str>) -> bool {
        self.access.is_some() && self.key_here(path, spaces).is_some_and(|key| !self.allows(&key, owner))
    }
}

pub fn marked(owner: Option<&str>) -> String {
    match owner {
        Some(owner) => owner.bytes().fold("o".to_owned(), |text, byte| format!("{text}{byte:02x}")),
        None => "none".to_owned(),
    }
}

pub fn owner_marked(mark: &str) -> Option<String> {
    let digits = mark.strip_prefix('o')?;
    let pairs = (0..digits.len()).step_by(2).map(|at| digits.get(at..at + 2)).collect::<Option<Vec<&str>>>()?;
    let bytes = pairs.into_iter().map(|pair| u8::from_str_radix(pair, 16).ok()).collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Only(&'static str);

    impl Access for Only {
        fn may_read(&self, _: &Key, owner: Option<&str>) -> Result<bool, String> {
            match owner {
                Some("broken") => Err("no database".into()),
                owner => Ok(owner == Some(self.0)),
            }
        }
    }

    #[test]
    fn an_owner_s_mark_reads_back_and_anything_else_is_nobody() {
        for owner in ["ana", "service:agent:dev", "u-ção"] {
            let mark = marked(Some(owner));
            assert!(mark.chars().all(|letter| letter.is_ascii_alphanumeric()), "{mark}");
            assert_eq!(owner_marked(&mark).as_deref(), Some(owner));
        }
        for wrong in ["none", "", "oz", "oabc", "x61"] {
            assert_eq!(owner_marked(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_path_into_the_storage_is_seen_however_it_is_written_and_an_unknown_answer_refuses() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("attachments/ab/a.txt");
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(&file, "x").expect("file");
        let objects = Objects::folder(dir.path());
        assert!(!objects.refuses(&file, &["attachments"], None), "nobody guards it");
        let objects = objects.guarded(Arc::new(Only("ana")));
        let around = dir.path().join("attachments/ab/../ab/a.txt");
        for path in [&file, &around] {
            assert!(objects.refuses(path, &["attachments"], Some("bia")) && objects.refuses(path, &["attachments"], None));
            assert!(!objects.refuses(path, &["attachments"], Some("ana")));
        }
        assert!(objects.refuses(&file, &["attachments"], Some("broken")));
        let other = tempfile::tempdir().expect("other");
        let mine = other.path().join("attachments/ab.txt");
        std::fs::create_dir_all(mine.parent().expect("parent")).expect("folder");
        std::fs::write(&mine, "x").expect("file");
        assert!(!objects.refuses(&mine, &["attachments"], Some("bia")), "a project's own folder of that name");
    }
}
