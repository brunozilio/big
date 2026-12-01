use std::path::Path;
use std::sync::{Arc, OnceLock};

use platform::signing::Signer;
use store::Store;

const PUBLIC: &str = "browser.logic_key";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub signature: String,
    pub key: String,
}

static SIGNED: OnceLock<Option<Signed>> = OnceLock::new();

pub fn prepare(data: &Path) -> Option<&'static Signed> {
    SIGNED
        .get_or_init(|| match made(data) {
            Ok(signed) => Some(signed),
            Err(error) => {
                tracing::warn!(%error, "the browser logic could not be signed; paired browsers will refuse it");
                None
            }
        })
        .as_ref()
}

pub fn signed() -> Option<&'static Signed> {
    SIGNED.get().and_then(Option::as_ref)
}

pub fn signature_of(key: &str) -> Result<Signed, String> {
    let signer = Signer::from_text(key)?;
    Ok(Signed { signature: signer.sign(browser::logic().code.as_bytes()), key: signer.public() })
}

pub trait KeyShelf: Send + Sync {
    fn kept_or(&self, make: &dyn Fn() -> Result<String, String>) -> Result<String, String>;
}

static STORE: OnceLock<Arc<Store>> = OnceLock::new();
static SHELF: OnceLock<Arc<dyn KeyShelf>> = OnceLock::new();

pub fn share(store: &Arc<Store>) {
    let _ = STORE.set(Arc::clone(store));
}

pub fn keep_key_in(shelf: Arc<dyn KeyShelf>) {
    let _ = SHELF.set(shelf);
}

fn made(data: &Path) -> Result<Signed, String> {
    let signature = brand::browser::LOGIC_SIGNATURE_FILE.get();
    if !signature.is_empty() {
        return Ok(Signed {
            signature: read(Path::new(signature))?,
            key: read(Path::new(brand::browser::LOGIC_KEY_FILE.get()))?,
        });
    }
    let file = Path::new(brand::browser::LOGIC_SIGNING_KEY.get());
    match STORE.get() {
        Some(store) => of_every_server(store, data, file, SHELF.get().map(AsRef::as_ref)),
        None => signature_of(&local_key(&data.join(file))?),
    }
}

fn of_every_server(store: &Store, data: &Path, file: &Path, shelf: Option<&dyn KeyShelf>) -> Result<Signed, String> {
    if file.is_absolute() {
        return signature_of(&read(file)?);
    }
    let path = data.join(file);
    let key = match shelf {
        Some(shelf) => shelf.kept_or(&|| if path.exists() { read(&path) } else { Signer::generated() })?,
        None if path.exists() => read(&path)?,
        None => {
            return Err(format!(
                "{} is made on one server only; with a shared database, name in logic_signing_key a file every server reads",
                path.display()
            ));
        }
    };
    let signed = signature_of(&key)?;
    if first_key(store, &signed.key)? != signed.key {
        return Err(format!("{} is not the key the other servers sign with", path.display()));
    }
    Ok(signed)
}

fn first_key(store: &Store, public: &str) -> Result<String, String> {
    let kept = store.with_preferences(|kept| match kept.get(PUBLIC)? {
        Some(first) => Ok(first),
        None => {
            let first = serde_json::json!(public);
            kept.set(PUBLIC, &first)?;
            Ok(first)
        }
    });
    let first = kept.map_err(|error| error.to_string())?;
    first.as_str().map(str::to_owned).ok_or_else(|| "the key of the browser logic is not a text".to_owned())
}

fn local_key(path: &Path) -> Result<String, String> {
    if let Ok(kept) = std::fs::read_to_string(path) {
        return Ok(kept);
    }
    let made = Signer::generated()?;
    platform::private_file::write(path, made.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(made)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(std::sync::Mutex<Option<String>>);

    impl KeyShelf for One {
        fn kept_or(&self, make: &dyn Fn() -> Result<String, String>) -> Result<String, String> {
            let mut kept = self.0.lock().unwrap_or_else(|_| unreachable!());
            if kept.is_none() {
                *kept = Some(make()?);
            }
            kept.clone().ok_or_else(String::new)
        }
    }

    #[test]
    fn with_a_shared_database_no_server_makes_a_key_of_its_own() {
        let store = Store::in_memory(0).unwrap_or_else(|_| unreachable!());
        let (a, b) = (tempfile::tempdir().unwrap_or_else(|_| unreachable!()), tempfile::tempdir().unwrap_or_else(|_| unreachable!()));
        let file = Path::new("logic.key");
        assert!(of_every_server(&store, a.path(), file, None).is_err());
        assert!(!a.path().join(file).exists(), "nothing was written");
        let mounted = a.path().join("mounted.key");
        local_key(&mounted).unwrap_or_else(|error| panic!("{error}"));
        let one = of_every_server(&store, a.path(), &mounted, None);
        assert_eq!(one, of_every_server(&store, b.path(), &mounted, None));
        assert!(one.is_ok());
        let shelf = One(std::sync::Mutex::new(None));
        let first = of_every_server(&store, a.path(), file, Some(&shelf));
        assert!(first.is_ok() && first == of_every_server(&store, b.path(), file, Some(&shelf)));
    }

    #[test]
    fn a_server_with_another_key_on_its_disk_does_not_sign() {
        let store = Store::in_memory(0).unwrap_or_else(|_| unreachable!());
        let (a, b) = (tempfile::tempdir().unwrap_or_else(|_| unreachable!()), tempfile::tempdir().unwrap_or_else(|_| unreachable!()));
        let file = Path::new("logic.key");
        for folder in [&a, &b] {
            local_key(&folder.path().join(file)).unwrap_or_else(|error| panic!("{error}"));
        }
        assert!(of_every_server(&store, a.path(), file, None).is_ok());
        assert!(of_every_server(&store, b.path(), file, None).is_err());
        assert!(of_every_server(&store, a.path(), file, None).is_ok());
    }

    #[test]
    fn the_local_key_is_made_once_and_signs_the_served_logic() {
        let data = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let first = made(data.path()).unwrap_or_else(|error| panic!("{error}"));
        let again = made(data.path()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(first, again);
        assert!(platform::signing::verified(&first.key, browser::logic().code.as_bytes(), &first.signature));
    }
}
