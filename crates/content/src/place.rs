use std::borrow::Cow;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Live,
    Installed,
    Embedded,
}

static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

struct Links {
    layers: Vec<Layer>,
    roots: Vec<PathBuf>,
    base: Vec<Layer>,
}

type Linked = &'static Links;

static LINKS: std::sync::RwLock<Option<Linked>> = std::sync::RwLock::new(None);

fn held_links() -> Option<Linked> {
    *LINKS.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn leaked(layers: Vec<Layer>) -> Linked {
    let (base, layers): (Vec<Layer>, Vec<Layer>) = layers.into_iter().partition(|layer| layer.base);
    let roots = layers.iter().map(|layer| layer.root.clone()).collect();
    Box::leak(Box::new(Links { layers, roots, base }))
}

const MANIFEST: &str = "package.json";

const SKIPPED: &str = "node_modules";

const SKILLS: &str = "skills";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub name: String,
    pub root: PathBuf,
    pub ignore: Vec<String>,
    pub base: bool,
}

fn name_of(folder: &Path) -> String {
    folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

impl From<PathBuf> for Layer {
    fn from(folder: PathBuf) -> Self {
        Layer::of(&folder).unwrap_or_else(|_| Layer { name: name_of(&folder), root: folder, ignore: Vec::new(), base: false })
    }
}

fn relative(text: &str) -> Option<String> {
    let path = Path::new(text.trim());
    let plain = path.components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir));
    let normalized = super::normalized(path)?;
    plain.then_some(normalized)
}

impl Layer {
    pub fn of(folder: &Path) -> Result<Layer, String> {
        let manifest = folder.join(MANIFEST);
        let declared = match std::fs::read_to_string(&manifest) {
            Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|error| format!("{}: {error}", manifest.display()))?,
            Err(_) => serde_json::Value::Null,
        };
        let declared = &declared[brand::COMMAND];
        let content = match declared["content"].as_str() {
            None => String::new(),
            Some(text) => relative(text)
                .ok_or_else(|| format!("{}: the content folder {text} leaves the folder", manifest.display()))?,
        };
        let root = if content.is_empty() { folder.to_path_buf() } else { folder.join(&content) };
        if !root.is_dir() {
            return Err(format!("{}: the content folder {} does not exist", manifest.display(), root.display()));
        }
        let ignore = declared["ignore"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str);
        let ignore = ignore.filter_map(relative).filter(|path| !path.is_empty()).collect();
        let base = declared["base"].as_bool().unwrap_or(false);
        Ok(Layer { name: name_of(folder), root, ignore, base })
    }

    fn skips(&self, path: &str) -> bool {
        path.split('/').any(|part| part == SKIPPED)
            || self.ignore.iter().any(|ignored| path == ignored || path.starts_with(&format!("{ignored}/")))
    }

    pub fn file(&self, path: &str) -> Option<PathBuf> {
        if self.skips(path) {
            return None;
        }
        super::override_path(&self.root, path)
    }
}

pub fn use_links<T: Into<Layer>>(layers: Vec<T>) -> Result<(), Vec<Layer>> {
    let layers: Vec<Layer> = layers.into_iter().map(Into::into).collect();
    let mut held = LINKS.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if held.is_some() {
        return Err(layers);
    }
    *held = Some(leaked(layers));
    drop(held);
    super::base::forget();
    Ok(())
}

pub fn relink<T: Into<Layer>>(layers: Vec<T>) -> usize {
    let fresh = leaked(layers.into_iter().map(Into::into).collect());
    *LINKS.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
    *LINKED.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    super::base::forget();
    super::install::install();
    fresh.layers.len() + fresh.base.len()
}

pub fn linked_layers() -> &'static [Layer] {
    held_links().map_or(&[], |links| links.layers.as_slice())
}

pub fn links() -> &'static [PathBuf] {
    held_links().map_or(&[], |links| links.roots.as_slice())
}

pub fn base_layers() -> &'static [Layer] {
    held_links().map_or(&[], |links| links.base.as_slice())
}

const PEOPLES: [&str; 3] = ["workspaces", "worktrees", "scratch"];

fn own_folder(folder: &Path) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir())
        && std::fs::symlink_metadata(folder.join(".git")).is_err()
}

fn linked_by_the_product(folder: &Path, entry: &std::fs::DirEntry) -> bool {
    let peoples = |target: &Path| {
        let data = folder.parent().and_then(|data| data.canonicalize().ok());
        data.is_some_and(|data| PEOPLES.iter().any(|name| target.starts_with(data.join(name))))
    };
    let link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
    let from_people = || brand::tenants::several() && entry.path().canonicalize().is_ok_and(|target| peoples(&target));
    let allowed = link && !from_people();
    if !allowed {
        tracing::warn!(path = %entry.path().display(), "a folder that was not installed is not content");
    }
    allowed
}

pub fn linked_roots(folder: &Path) -> Vec<Layer> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    if !own_folder(folder) {
        return Vec::new();
    }
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter(|entry| linked_by_the_product(folder, entry))
        .filter_map(|entry| Some((entry.file_name().to_string_lossy().into_owned(), std::fs::canonicalize(entry.path()).ok()?)))
        .filter(|(_, root)| root.is_dir())
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
        .into_iter()
        .filter_map(|(name, folder)| match Layer::of(&folder) {
            Ok(layer) => Some(Layer { name, ..layer }),
            Err(error) => {
                tracing::warn!(%error, "a linked folder is skipped");
                None
            }
        })
        .collect()
}

pub(crate) fn linked(path: &str) -> Option<Vec<u8>> {
    linked_layers().iter().filter_map(|layer| layer.file(path)).find_map(|file| std::fs::read(file).ok())
}

pub fn is_linked(path: &str) -> bool {
    !super::disabled(path) && linked_layers().iter().filter_map(|layer| layer.file(path)).any(|file| file.is_file())
}

static LINKED: std::sync::RwLock<Option<&'static [&'static str]>> = std::sync::RwLock::new(None);

fn gather(layer: &Layer, dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Some(relative) = path.strip_prefix(&layer.root).ok().map(|relative| relative.to_string_lossy().replace('\\', "/")) else {
            continue;
        };
        if layer.skips(&relative) {
            continue;
        }
        if path.is_dir() {
            gather(layer, &path, found);
        } else if !super::is_test(&path) {
            found.push(relative);
        }
    }
}

fn listed_links() -> &'static [&'static str] {
    let mut found = Vec::new();
    for layer in linked_layers() {
        gather(layer, &layer.root, &mut found);
    }
    found.retain(|path| !super::disabled(path) && super::builtin(path).is_none());
    found.sort();
    found.dedup();
    let leaked: Vec<&'static str> = found.into_iter().map(|path| &*Box::leak(path.into_boxed_str())).collect();
    Box::leak(leaked.into_boxed_slice())
}

pub fn linked_files() -> &'static [&'static str] {
    if let Some(found) = *LINKED.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
        return found;
    }
    let mut held = LINKED.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    held.get_or_insert_with(listed_links)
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
        Mode::Live => Some(live_root().join(SKILLS)),
        Mode::Installed => {
            super::install_once();
            folder().map(|folder| folder.join(SKILLS))
        }
        Mode::Embedded => super::install::extracted_skills(),
    }
}

pub fn skill_folders() -> Vec<PathBuf> {
    let linked = linked_layers().iter().filter_map(|layer| layer.file(SKILLS)).filter(|folder| folder.is_dir());
    skills().into_iter().chain(linked).collect()
}

pub fn shipped(path: &str) -> Option<Cow<'static, [u8]>> {
    if super::disabled(path) {
        return None;
    }
    linked(path).map(Cow::Owned).or_else(|| platform(path))
}

pub(crate) fn platform(path: &str) -> Option<Cow<'static, [u8]>> {
    if mode() == Mode::Live
        && let Some(file) = super::override_path(live_root(), path)
        && let Ok(bytes) = std::fs::read(file)
    {
        return Some(Cow::Owned(bytes));
    }
    super::base::repository(path).map(Cow::Owned).or_else(|| super::builtin(path))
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
        assert_eq!(roots.iter().map(|layer| layer.root.clone()).collect::<Vec<_>>(), vec![std::fs::canonicalize(&repo).expect("canonical")]);
        assert_eq!(use_links(roots), Ok(()));
        assert_eq!(shipped("agents/linked-only.ts").as_deref(), Some(b"export const spec = {};\n".as_slice()));
        assert!(super::super::listed("agents/").contains(&"agents/linked-only.ts".to_owned()));
        let builtin = super::super::paths().into_iter().find(|path| path.starts_with("agents/")).expect("an agent");
        assert!(shipped(builtin).is_some(), "{builtin} is still shipped");
        assert!(is_linked("agents/linked-only.ts"));
        assert!(!is_linked(builtin), "{builtin} comes from the binary");
    }

    #[test]
    fn a_folder_the_product_did_not_link_is_not_content() {
        let base = tempfile::tempdir().expect("folder");
        let links = base.path().join("links");
        for folder in ["links/cloned/agents", "workspaces/ana/r1/agents", "repo/agents"] {
            std::fs::create_dir_all(base.path().join(folder)).expect("dir");
        }
        std::os::unix::fs::symlink(base.path().join("repo"), links.join("repo")).expect("link");
        std::os::unix::fs::symlink(base.path().join("workspaces/ana/r1"), links.join("theirs")).expect("link");
        let names = |links: &Path| linked_roots(links).into_iter().map(|layer| layer.name).collect::<Vec<_>>();
        assert_eq!(names(&links), ["repo", "theirs"], "a folder that is not a link was cloned there by someone");
        brand::tenants::force(true);
        assert_eq!(names(&links), ["repo"], "with several people, no one's own folder is content");
        std::fs::create_dir(links.join(".git")).expect("cloned over");
        assert!(names(&links).is_empty());
        std::os::unix::fs::symlink(base.path().join("workspaces/ana"), base.path().join("other")).expect("link");
        assert!(names(&base.path().join("other")).is_empty());
    }

    #[test]
    fn relinking_brings_in_a_new_folder_and_the_files_added_since() {
        let base = tempfile::tempdir().expect("folder");
        let (first, second) = (base.path().join("first"), base.path().join("second"));
        std::fs::create_dir_all(first.join("agents")).expect("dir");
        std::fs::create_dir_all(second.join("agents")).expect("dir");
        std::fs::write(first.join("agents/one-relinked.ts"), "export const spec = {};\n").expect("write");
        assert_eq!(use_links(vec![first.clone()]), Ok(()));
        assert!(linked_files().contains(&"agents/one-relinked.ts"));
        std::fs::write(second.join("agents/two-relinked.ts"), "export const spec = {};\n").expect("write");
        assert!(!linked_files().contains(&"agents/two-relinked.ts"), "the listing holds until a reload");
        assert_eq!(relink(vec![first, second]), 2);
        assert!(linked_files().contains(&"agents/two-relinked.ts"));
        assert!(is_linked("agents/two-relinked.ts"));
    }

    #[test]
    fn a_linked_folder_whose_package_names_a_content_folder_ships_only_what_is_inside_and_not_ignored() {
        let base = tempfile::tempdir().expect("folder");
        let repo = base.path().join("repo");
        for path in ["src/agents/kept.ts", "src/test/fixtures/agents/skipped.ts", "src/node_modules/x/agents/no.ts", "agents/outside.ts"] {
            let file = repo.join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, "export const spec = {};\n").expect("write");
        }
        let manifest = serde_json::json!({ brand::COMMAND: { "content": "./src", "ignore": ["test/fixtures"] } });
        std::fs::write(repo.join("package.json"), manifest.to_string()).expect("write");
        let links = base.path().join("links");
        std::fs::create_dir_all(&links).expect("dir");
        std::os::unix::fs::symlink(&repo, links.join("repo")).expect("link");
        let layers = linked_roots(&links);
        assert_eq!(layers[0].root, std::fs::canonicalize(&repo).expect("canonical").join("src"));
        assert_eq!(use_links(layers), Ok(()));
        assert!(shipped("agents/kept.ts").is_some());
        assert!(shipped("agents/outside.ts").is_none(), "the folder around the content folder is not content");
        assert!(shipped("test/fixtures/agents/skipped.ts").is_none());
        let files = linked_files();
        assert!(files.contains(&"agents/kept.ts"), "{files:?}");
        assert!(!files.iter().any(|file| file.starts_with("test/fixtures") || file.contains("node_modules")), "{files:?}");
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
