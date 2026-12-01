use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

pub const MOST_BYTES: usize = 1024 * 1024;
const MOST_KEY: usize = 120;
pub(crate) const FOLDER: &str = ".saved";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub text: String,
    pub secret: bool,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saving<'a> {
    pub text: &'a str,
    pub secret: bool,
    pub seen: Option<&'a str>,
}

pub trait Keeper: Send + Sync {
    fn saved(&self, plugin: &str, key: &str) -> Result<Option<Saved>, String>;
    fn save(&self, plugin: &str, key: &str, saving: &Saving<'_>) -> Result<String, String>;
    fn discard(&self, plugin: &str, key: &str, seen: Option<&str>) -> Result<(), String>;
    fn keys(&self, plugin: &str) -> Result<Vec<String>, String>;
}

static KEEPER: RwLock<Option<Arc<dyn Keeper>>> = RwLock::new(None);

pub fn keep_saved(keeper: Arc<dyn Keeper>) {
    *KEEPER.write().unwrap_or_else(PoisonError::into_inner) = Some(keeper);
}

pub(crate) fn keeper(root: &Path) -> Arc<dyn Keeper> {
    let chosen = KEEPER.read().unwrap_or_else(PoisonError::into_inner).clone();
    chosen.unwrap_or_else(|| Arc::new(InFolder { root: root.join(FOLDER) }))
}

pub fn overtaken(key: &str) -> String {
    format!("{key} was saved by someone else meanwhile; read it again")
}

pub(crate) fn checked(key: &str) -> Result<&str, String> {
    let fine = key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if fine && !key.is_empty() && key.len() <= MOST_KEY && !key.starts_with('.') {
        Ok(key)
    } else {
        Err(format!("{key:?} is not a key: use letters, digits, '.', '_' and '-'"))
    }
}

#[derive(Debug)]
pub struct InFolder {
    root: PathBuf,
}

impl InFolder {
    fn folder(&self, plugin: &str) -> PathBuf {
        self.root.join(plugin)
    }

    fn file(&self, plugin: &str, key: &str) -> PathBuf {
        self.folder(plugin).join(format!("{key}.json"))
    }

    fn read(&self, plugin: &str, key: &str) -> Result<Option<Saved>, String> {
        let file = self.file(plugin, key);
        match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).map(Some).map_err(|error| format!("{}: {error}", file.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{}: {error}", file.display())),
        }
    }

    fn held(&self, plugin: &str, key: &str) -> Result<platform::file_lock::Exclusive, String> {
        let folder = self.folder(plugin);
        let failed = |error: std::io::Error| format!("{}: {error}", folder.display());
        std::fs::create_dir_all(&folder).map_err(failed)?;
        for at in [&self.root, &folder] {
            platform::make_private_dir(at).map_err(failed)?;
        }
        platform::file_lock::Exclusive::on(&self.file(plugin, key)).map_err(failed)
    }
}

pub fn fits(found: Option<&str>, seen: Option<&str>, key: &str) -> Result<(), String> {
    match seen {
        Some(seen) if found.unwrap_or_default() != seen => Err(overtaken(key)),
        _ => Ok(()),
    }
}

impl Keeper for InFolder {
    fn saved(&self, plugin: &str, key: &str) -> Result<Option<Saved>, String> {
        self.read(plugin, key)
    }

    fn save(&self, plugin: &str, key: &str, saving: &Saving<'_>) -> Result<String, String> {
        let _held = self.held(plugin, key)?;
        let found = self.read(plugin, key)?;
        fits(found.as_ref().map(|saved| saved.revision.as_str()), saving.seen, key)?;
        let saved = Saved { text: saving.text.to_owned(), secret: saving.secret, revision: platform::unique() };
        let text = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
        platform::private_file::replace(&self.file(plugin, key), &text).map_err(|error| error.to_string())?;
        Ok(saved.revision)
    }

    fn discard(&self, plugin: &str, key: &str, seen: Option<&str>) -> Result<(), String> {
        let _held = self.held(plugin, key)?;
        let Some(found) = self.read(plugin, key)? else { return Ok(()) };
        fits(Some(&found.revision), seen, key)?;
        std::fs::remove_file(self.file(plugin, key)).map_err(|error| error.to_string())
    }

    fn keys(&self, plugin: &str) -> Result<Vec<String>, String> {
        let Ok(entries) = std::fs::read_dir(self.folder(plugin)) else { return Ok(Vec::new()) };
        let names = entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        let mut keys: Vec<String> = names
            .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
            .filter(|key| !key.starts_with('.'))
            .collect();
        keys.sort();
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_plugin_saves_stays_private_to_it_and_a_late_write_is_refused() {
        let data = tempfile::tempdir().expect("data");
        let kept = InFolder { root: data.path().join(FOLDER) };
        let saving = |text: &'static str, seen| Saving { text, secret: true, seen };
        let first = kept.save("one", "token", &saving("a", Some(""))).expect("first");
        assert!(kept.save("one", "token", &saving("b", Some(""))).is_err_and(|why| why.contains("someone else")));
        let second = kept.save("one", "token", &saving("b", Some(&first))).expect("second");
        let found = kept.saved("one", "token").expect("read").expect("there");
        assert_eq!((found.text.as_str(), found.secret, &found.revision), ("b", true, &second));
        assert_eq!(kept.saved("two", "token").expect("read"), None);
        assert_eq!(kept.keys("one").expect("keys"), ["token"]);
        assert!(kept.discard("one", "token", Some(&first)).is_err());
        kept.discard("one", "token", None).expect("gone");
        assert_eq!((kept.saved("one", "token").expect("read"), kept.keys("one").expect("keys")), (None, Vec::new()));
        for key in ["", ".x", "a/b", "../x", &"k".repeat(200)] {
            assert!(checked(key).is_err(), "{key}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(data.path().join(FOLDER)).expect("folder").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
    }
}
