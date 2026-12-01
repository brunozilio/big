use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = ".content.json";

pub const CACHE: &str = ".builtin";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub written: Vec<String>,
    pub kept: Vec<String>,
    pub removed: Vec<String>,
}

pub(crate) fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub(crate) fn read_manifest(folder: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(folder.join(MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let staging = path.with_file_name(format!(".{name}.{}", unique()));
    let written = std::fs::write(&staging, bytes).and_then(|()| std::fs::rename(&staging, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    written
}

fn unique() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    static KEYS: std::sync::OnceLock<RandomState> = std::sync::OnceLock::new();
    let keys = KEYS.get_or_init(RandomState::new);
    format!("{:016x}", keys.hash_one(NEXT.fetch_add(1, Ordering::Relaxed)))
}

pub(crate) fn untouched(folder: &Path, path: &str, bytes: &[u8]) -> bool {
    read_manifest(folder).get(path).is_some_and(|known| *known == fingerprint(bytes))
}

pub fn install_files(folder: &Path, files: &[(&str, &[u8])]) -> std::io::Result<Installed> {
    let previous = read_manifest(folder);
    let mut manifest = BTreeMap::new();
    let mut installed = Installed::default();
    for (path, bytes) in files {
        let Some(target) = super::override_path(folder, path) else { continue };
        let shipped = fingerprint(bytes);
        let on_disk = std::fs::read(&target).ok().map(|bytes| fingerprint(&bytes));
        let ours = on_disk.is_none() || on_disk == previous.get(*path).cloned() || on_disk.as_ref() == Some(&shipped);
        if !ours {
            installed.kept.push((*path).to_owned());
            if let Some(known) = previous.get(*path) {
                manifest.insert((*path).to_owned(), known.clone());
            }
            continue;
        }
        if on_disk.as_ref() != Some(&shipped) {
            write_atomically(&target, bytes)?;
            installed.written.push((*path).to_owned());
        }
        manifest.insert((*path).to_owned(), shipped);
    }
    for (path, known) in &previous {
        if manifest.contains_key(path) || files.iter().any(|(shipped, _)| shipped == path) {
            continue;
        }
        let Some(target) = super::override_path(folder, path) else { continue };
        match std::fs::read(&target) {
            Ok(bytes) if &fingerprint(&bytes) == known => {
                std::fs::remove_file(&target)?;
                installed.removed.push(path.clone());
            }
            Ok(_) => {
                manifest.insert(path.clone(), known.clone());
            }
            Err(_) => {}
        }
    }
    let text = serde_json::to_string_pretty(&manifest).map_err(std::io::Error::other)?;
    write_atomically(&folder.join(MANIFEST), text.as_bytes())?;
    Ok(installed)
}

pub fn branded(bytes: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => brand::text(text).into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

pub fn install_once() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(install);
}

pub(crate) fn install() {
    if super::mode() != super::Mode::Installed {
        return;
    }
    let Some(folder) = super::folder() else { return };
    let branded: Vec<(&str, Vec<u8>)> =
        super::base::files().iter().map(|(path, bytes)| (*path, branded(bytes))).collect();
    let files: Vec<(&str, &[u8])> = branded.iter().map(|(path, bytes)| (*path, bytes.as_slice())).collect();
    match install_files(&folder, &files) {
        Ok(installed) if !installed.kept.is_empty() => {
            tracing::info!(kept = ?installed.kept, "edited copies in the user's folder are kept")
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, folder = %folder.display(), "the content was not copied"),
    }
}

pub fn extract(root: &Path, prefix: &str) -> std::io::Result<()> {
    let files = super::base::files();
    let shipped: Vec<&str> = files.keys().copied().filter(|path| path.starts_with(prefix)).collect();
    for stale in super::listed_in(Some(root), prefix).iter().filter(|path| !shipped.contains(&path.as_str())) {
        if let Some(file) = super::override_path(root, stale) {
            std::fs::remove_file(file)?;
        }
    }
    for (path, bytes) in files.iter().filter(|(path, _)| path.starts_with(prefix)) {
        let Some(file) = super::override_path(root, path) else { continue };
        let bytes = branded(bytes);
        if std::fs::read(&file).ok().as_deref() != Some(bytes.as_slice()) {
            write_atomically(&file, &bytes)?;
        }
    }
    Ok(())
}

pub(crate) fn extracted_skills() -> Option<PathBuf> {
    static DONE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DONE.get_or_init(|| {
        let root = super::home()?.join(CACHE);
        match extract(&root, "skills/") {
            Ok(()) => Some(root.join("skills")),
            Err(error) => {
                tracing::warn!(%error, folder = %root.display(), "the built-in skills were not unpacked");
                None
            }
        }
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_installed_copy_gives_way_to_the_built_in_and_an_edited_one_wins() {
        let folder = tempfile::tempdir().expect("folder");
        let shipped: [(&str, &[u8]); 1] = [("tools/A.ts", b"old")];
        install_files(folder.path(), &shipped).expect("install");
        assert_eq!(crate::user_text(Some(folder.path()), "tools/A.ts"), None, "an untouched copy is not an override");
        std::fs::write(folder.path().join("tools/A.ts"), "mine").expect("edit");
        assert_eq!(crate::user_text(Some(folder.path()), "tools/A.ts").as_deref(), Some("mine"));
        std::fs::write(folder.path().join("tools/B.ts"), "new").expect("write");
        assert_eq!(
            crate::user_text(Some(folder.path()), "tools/B.ts").as_deref(),
            Some("new"),
            "a file of the owner's own"
        );
    }

    #[test]
    fn copies_are_written_updated_while_untouched_and_kept_once_edited() {
        let folder = tempfile::tempdir().expect("folder");
        let first: [(&str, &[u8]); 2] = [("prompts/a.js", b"a1"), ("tools/B.js", b"b1")];
        let installed = install_files(folder.path(), &first).expect("install");
        assert_eq!(installed.written, ["prompts/a.js", "tools/B.js"]);
        assert_eq!(std::fs::read(folder.path().join("tools/B.js")).expect("b"), b"b1");

        assert_eq!(install_files(folder.path(), &first).expect("again"), Installed::default(), "nothing to do");

        std::fs::write(folder.path().join("tools/B.js"), b"mine").expect("edit");
        let second: [(&str, &[u8]); 2] = [("prompts/a.js", b"a2"), ("tools/B.js", b"b2")];
        let installed = install_files(folder.path(), &second).expect("update");
        assert_eq!(installed.written, ["prompts/a.js"]);
        assert_eq!(installed.kept, ["tools/B.js"]);
        assert_eq!(std::fs::read(folder.path().join("prompts/a.js")).expect("a"), b"a2");
        assert_eq!(std::fs::read(folder.path().join("tools/B.js")).expect("b"), b"mine");
        assert_eq!(install_files(folder.path(), &second).expect("kept").kept, ["tools/B.js"], "still the user's");
    }

    #[test]
    fn a_file_no_longer_shipped_goes_unless_the_user_edited_it() {
        let folder = tempfile::tempdir().expect("folder");
        let first: [(&str, &[u8]); 2] = [("prompts/old.js", b"old"), ("prompts/edited.js", b"x")];
        install_files(folder.path(), &first).expect("install");
        std::fs::write(folder.path().join("prompts/edited.js"), b"mine").expect("edit");
        let installed = install_files(folder.path(), &[]).expect("update");
        assert_eq!(installed.removed, ["prompts/old.js"]);
        assert!(!folder.path().join("prompts/old.js").exists());
        assert!(folder.path().join("prompts/edited.js").exists());
    }

    #[test]
    fn text_is_written_with_the_product_s_name_and_other_bytes_as_they_are() {
        let named = branded(b"Ask {{NAME}} in {{DIR}}.");
        assert_eq!(String::from_utf8(named).expect("text"), format!("Ask {} in {}.", brand::NAME, brand::DIR));
        assert_eq!(branded(&[0xff, 0xfe]), [0xff, 0xfe]);
    }

    #[test]
    fn unpacking_restores_the_shipped_files_and_drops_everything_else() {
        let root = tempfile::tempdir().expect("root");
        let files = crate::base::files();
        let (path, bytes) = files
            .iter()
            .find(|(path, _)| path.contains('/'))
            .expect("a shipped file");
        let prefix = format!("{}/", path.split('/').next().unwrap_or_default());
        extract(root.path(), &prefix).expect("unpack");
        let file = root.path().join(path);
        assert_eq!(std::fs::read(&file).expect("unpacked"), branded(bytes));
        std::fs::write(&file, b"edited").expect("edit");
        std::fs::write(root.path().join(&prefix).join("extra.md"), b"mine").expect("extra");
        extract(root.path(), &prefix).expect("again");
        assert_eq!(std::fs::read(&file).expect("restored"), branded(bytes), "an edit does not survive");
        assert!(!root.path().join(&prefix).join("extra.md").exists());
        assert!(!root.path().join(MANIFEST).exists(), "nothing marks it as the user's folder");
    }

    #[test]
    fn only_plain_paths_are_written() {
        let folder = tempfile::tempdir().expect("folder");
        let files: [(&str, &[u8]); 1] = [("../escape.js", b"no")];
        assert_eq!(install_files(folder.path(), &files).expect("install"), Installed::default());
    }
}
