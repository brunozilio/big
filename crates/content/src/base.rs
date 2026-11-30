use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use super::place::Layer;

pub(crate) type Files = BTreeMap<&'static str, Cow<'static, [u8]>>;

static HELD: RwLock<Option<Arc<Files>>> = RwLock::new(None);

static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

fn kept(name: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(name) {
        return known;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(leaked);
    leaked
}

pub fn repository_roots() -> Vec<PathBuf> {
    if !cfg!(debug_assertions) {
        return Vec::new();
    }
    [super::embedded::ROOT, super::embedded::SDK].iter().map(PathBuf::from).filter(|root| root.is_dir()).collect()
}

fn add(files: &mut Files, layer: &Layer) {
    let mut found = Vec::new();
    super::modules::walk(&layer.root, &layer.root, &mut found);
    for path in found.iter().filter(|path| path.contains('/') || !path.starts_with("package")) {
        let Some(file) = layer.file(path).filter(|_| !super::disabled(path)) else { continue };
        if let Ok(bytes) = std::fs::read(file) {
            files.insert(kept(path), Cow::Owned(bytes));
        }
    }
}

pub(crate) fn gathered(layers: &[Layer], repositories: &[PathBuf]) -> Files {
    let mut files = Files::new();
    for layer in layers.iter().rev() {
        add(&mut files, layer);
    }
    for root in repositories.iter().rev() {
        add(&mut files, &Layer { name: String::new(), root: root.clone(), ignore: Vec::new(), base: true });
    }
    files.extend(super::embedded::FILES.iter().map(|(path, bytes)| (*path, Cow::Borrowed(*bytes))));
    files
}

pub(crate) fn files() -> Arc<Files> {
    if let Some(held) = HELD.read().unwrap_or_else(PoisonError::into_inner).as_ref() {
        return Arc::clone(held);
    }
    let fresh = Arc::new(gathered(super::place::base_layers(), &repository_roots()));
    Arc::clone(HELD.write().unwrap_or_else(PoisonError::into_inner).insert(fresh))
}

pub(crate) fn forget() {
    *HELD.write().unwrap_or_else(PoisonError::into_inner) = None;
}

pub(crate) fn repository(path: &str) -> Option<Vec<u8>> {
    let roots = repository_roots();
    let root = roots.iter().find(|root| *root == Path::new(super::embedded::SDK))?;
    path.strip_prefix(super::SDK).filter(|rest| rest.starts_with('/'))?;
    std::fs::read(super::override_path(root, path)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(root: &Path, files: &[(&str, &str)]) -> Layer {
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, text).expect("write");
        }
        Layer { name: "base".into(), root: root.to_path_buf(), ignore: Vec::new(), base: true }
    }

    #[test]
    fn a_base_layer_ships_its_files_and_never_replaces_what_the_binary_carries() {
        let (one, two) = (tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two"));
        let first = layer(
            one.path(),
            &[("tools/A.ts", "first"), ("safety/hard.ts", "weak"), ("tools/A.test.ts", "test"), ("package.json", "{}")],
        );
        let second = layer(two.path(), &[("tools/A.ts", "second"), ("tools/B.ts", "second")]);
        let files = gathered(&[first, second], &[]);
        let text = |path: &str| files.get(path).map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        assert_eq!(text("tools/A.ts").as_deref(), Some("first"));
        assert_eq!(text("tools/B.ts").as_deref(), Some("second"));
        assert!(text("safety/hard.ts").is_some_and(|text| text != "weak"));
        assert_eq!((text("tools/A.test.ts"), text("package.json")), (None, None));
    }

    #[test]
    fn the_binary_carries_only_the_safety_floor() {
        let carried: Vec<&str> = super::super::embedded::FILES.iter().map(|(path, _)| *path).collect();
        assert!(!carried.is_empty() && carried.iter().all(|path| path.starts_with("safety/")), "{carried:?}");
    }

    #[test]
    fn the_repository_s_content_and_sdk_declare_themselves_as_base() {
        for root in [super::super::embedded::ROOT, super::super::embedded::SDK] {
            assert!(Layer::of(Path::new(root)).expect("a layer").base, "{root}");
        }
    }
}
