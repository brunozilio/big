use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use platform::keychain::Keychain;

const FILE: &str = "servers.token";

fn account(url: &str) -> String {
    format!("{} {url}", brand::COMMAND)
}

fn file(data: &Path) -> PathBuf {
    data.join(FILE)
}

fn in_file(data: &Path) -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(file(data)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn write_file(data: &Path, tokens: &BTreeMap<String, String>) -> Result<(), String> {
    let path = file(data);
    if tokens.is_empty() {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    let text = serde_json::to_string(tokens).map_err(|error| error.to_string())?;
    platform::private_file::replace(&path, text.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

fn read_with(keychain: &dyn Keychain, data: &Path, url: &str) -> Option<String> {
    let kept = keychain.get(&account(url)).ok().flatten().filter(|token| !token.is_empty());
    kept.or_else(|| in_file(data).remove(url))
}

fn keep_with(keychain: &dyn Keychain, data: &Path, url: &str, token: &str) -> Result<(), String> {
    let mut filed = in_file(data);
    if keychain.set(&account(url), token).is_ok() {
        return if filed.remove(url).is_some() { write_file(data, &filed) } else { Ok(()) };
    }
    filed.insert(url.to_owned(), token.to_owned());
    write_file(data, &filed)
}

fn forget_with(keychain: &dyn Keychain, data: &Path, url: &str) -> Result<(), String> {
    if keychain.get(&account(url)).ok().flatten().is_some_and(|token| !token.is_empty()) {
        keychain.set(&account(url), "").map_err(|error| error.to_string())?;
    }
    let mut filed = in_file(data);
    if filed.remove(url).is_some() { write_file(data, &filed) } else { Ok(()) }
}

fn keychain() -> platform::keychain::SystemKeychain {
    platform::keychain::SystemKeychain::new(brand::NAME)
}

pub fn read(data: &Path, url: &str) -> Option<String> {
    read_with(&keychain(), data, url)
}

pub fn keep(data: &Path, url: &str, token: &str) -> Result<(), String> {
    keep_with(&keychain(), data, url, token)
}

pub fn forget(data: &Path, url: &str) -> Result<(), String> {
    forget_with(&keychain(), data, url)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use platform::keychain::Unreachable;

    use super::*;

    #[derive(Default)]
    struct Chain {
        kept: Mutex<BTreeMap<String, String>>,
        broken: bool,
    }

    impl Keychain for Chain {
        fn get(&self, account: &str) -> Result<Option<String>, Unreachable> {
            if self.broken {
                return Err(Unreachable("none".into()));
            }
            Ok(self.kept.lock().expect("kept").get(account).cloned())
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), Unreachable> {
            if self.broken {
                return Err(Unreachable("none".into()));
            }
            self.kept.lock().expect("kept").insert(account.to_owned(), secret.to_owned());
            Ok(())
        }
    }

    const URL: &str = "https://big.acme.com";

    #[test]
    fn a_token_stays_in_the_keychain_and_no_file_is_written() {
        let data = tempfile::tempdir().expect("data");
        let chain = Chain::default();
        keep_with(&chain, data.path(), URL, "t1").expect("kept");
        assert_eq!(read_with(&chain, data.path(), URL).as_deref(), Some("t1"));
        assert!(!file(data.path()).exists());
        forget_with(&chain, data.path(), URL).expect("forgotten");
        assert_eq!(read_with(&chain, data.path(), URL), None);
    }

    #[test]
    fn without_a_keychain_the_token_stays_in_a_file_only_the_owner_reads() {
        let data = tempfile::tempdir().expect("data");
        let chain = Chain { broken: true, ..Chain::default() };
        keep_with(&chain, data.path(), URL, "t1").expect("kept");
        assert_eq!(read_with(&chain, data.path(), URL).as_deref(), Some("t1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file(data.path())).expect("file").permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        forget_with(&chain, data.path(), URL).expect("forgotten");
        assert!(!file(data.path()).exists());
    }
}
