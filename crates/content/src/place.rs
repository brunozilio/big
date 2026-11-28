use std::borrow::Cow;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Live,
    Installed,
    Embedded,
}

static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

static LINKS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();

pub fn use_links(roots: Vec<PathBuf>) -> Result<(), Vec<PathBuf>> {
    LINKS.set(roots)
}

pub fn links() -> &'static [PathBuf] {
    LINKS.get().map_or(&[], Vec::as_slice)
}

pub fn linked_roots(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut roots: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| std::fs::canonicalize(entry.path()).ok())
        .filter(|root| root.is_dir())
        .collect();
    roots.sort();
    roots
}

fn linked(path: &str) -> Option<Vec<u8>> {
    links().iter().filter_map(|root| super::override_path(root, path)).find_map(|file| std::fs::read(file).ok())
}

pub fn is_linked(path: &str) -> bool {
    !super::disabled(path) && links().iter().filter_map(|root| super::override_path(root, path)).any(|file| file.is_file())
}

static LINKED: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();

const SKIPPED: &str = "node_modules";

fn gather(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == SKIPPED {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            gather(root, &path, found);
        } else if let Ok(relative) = path.strip_prefix(root) {
            found.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn linked_files() -> &'static [&'static str] {
    LINKED.get_or_init(|| {
        let mut found = Vec::new();
        for root in links() {
            gather(root, root, &mut found);
        }
        found.retain(|path| !super::disabled(path) && super::builtin(path).is_none());
        found.sort();
        found.dedup();
        found.into_iter().map(|path| &*Box::leak(path.into_boxed_str())).collect()
    })
}

pub fn use_folder(folder: PathBuf) -> Result<(), PathBuf> {
    FOLDER.set(folder)
}

pub fn installs() -> bool {
    !brand::content::INSTALL.trim().eq_ignore_ascii_case("false")
}

pub fn live_root() -> &'static Path {
    Path::new(super::embedded::ROOT)
}

pub fn mode() -> Mode {
    if FOLDER.get().is_some() {
        return Mode::Installed;
    }
    if cfg!(debug_assertions) && live_root().is_dir() {
        return Mode::Live;
    }
    if installs() { Mode::Installed } else { Mode::Embedded }
}

pub fn home() -> Option<PathBuf> {
    match FOLDER.get() {
        Some(folder) => Some(folder.clone()),
        None => std::env::home_dir().map(|home| home.join(brand::DIR)),
    }
}

pub fn folder() -> Option<PathBuf> {
    if mode() == Mode::Installed { home() } else { None }
}

pub fn skills() -> Option<PathBuf> {
    match mode() {
        Mode::Live => Some(live_root().join("skills")),
        Mode::Installed => {
            super::install_once();
            folder().map(|folder| folder.join("skills"))
        }
        Mode::Embedded => super::install::extracted_skills(),
    }
}

pub fn shipped(path: &str) -> Option<Cow<'static, [u8]>> {
    if super::disabled(path) {
        return None;
    }
    if let Some(bytes) = linked(path) {
        return Some(Cow::Owned(bytes));
    }
    platform(path)
}

pub(crate) fn platform(path: &str) -> Option<Cow<'static, [u8]>> {
    if mode() == Mode::Live
        && let Some(file) = super::override_path(live_root(), path)
        && let Ok(bytes) = std::fs::read(file)
    {
        return Some(Cow::Owned(bytes));
    }
    super::builtin(path).map(Cow::Borrowed)
}

pub fn live_paths(prefix: &str) -> Vec<String> {
    if mode() != Mode::Live {
        return Vec::new();
    }
    let mut found = Vec::new();
    super::modules::walk(live_root(), &live_root().join(prefix), &mut found);
    found.retain(|path| !super::disabled(path));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_folder_ships_its_files_and_lists_them_without_touching_the_built_in_ones() {
        let base = tempfile::tempdir().expect("folder");
        let repo = base.path().join("repo");
        std::fs::create_dir_all(repo.join("agents")).expect("dir");
        std::fs::write(repo.join("agents/linked-only.ts"), "export const spec = {};\n").expect("write");
        let links = base.path().join("links");
        std::fs::create_dir_all(&links).expect("dir");
        std::os::unix::fs::symlink(&repo, links.join("repo")).expect("link");
        let roots = linked_roots(&links);
        assert_eq!(roots, vec![std::fs::canonicalize(&repo).expect("canonical")]);
        assert_eq!(use_links(roots), Ok(()));
        assert_eq!(shipped("agents/linked-only.ts").as_deref(), Some(b"export const spec = {};\n".as_slice()));
        assert!(super::super::listed("agents/").contains(&"agents/linked-only.ts".to_owned()));
        let builtin = super::super::paths().into_iter().find(|path| path.starts_with("agents/")).expect("an agent");
        assert!(shipped(builtin).is_some(), "{builtin} is still shipped");
        assert!(is_linked("agents/linked-only.ts"));
        assert!(!is_linked(builtin), "{builtin} comes from the binary");
    }

    #[test]
    fn a_debug_build_reads_the_repository_s_content_as_it_is_now() {
        assert!(live_root().join("prompts").is_dir(), "{}", live_root().display());
        let path = super::super::paths().into_iter().find(|path| path.ends_with(".md")).expect("a text");
        let on_disk = std::fs::read(live_root().join(path)).expect("on disk");
        if mode() == Mode::Live {
            assert_eq!(shipped(path).as_deref(), Some(on_disk.as_slice()));
            assert_eq!(folder(), None, "nothing in the user's folder overrides it");
            assert_eq!(skills(), Some(live_root().join("skills")));
        }
    }
}
