use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use script::typescript::compile_named;

use super::declarations::STEPS;

const ENDINGS: [&str; 5] = ["", ".ts", ".js", "/index.ts", "/index.js"];

pub fn normalized(path: &Path) -> Option<String> {
    let mut parts = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::ParentDir => {
                if !parts.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.to_string_lossy().replace('\\', "/"))
}

fn on_disk(path: &str) -> bool {
    Path::new(path).is_absolute()
}

fn absolute(path: &Path) -> Option<String> {
    let root: PathBuf =
        path.components().take_while(|part| matches!(part, Component::Prefix(_) | Component::RootDir)).collect();
    let rest = normalized(path.strip_prefix(&root).ok()?)?;
    Some(root.join(rest).to_string_lossy().into_owned())
}

pub trait Source {
    fn text(&self, path: &str) -> Option<String>;

    fn exists(&self, path: &str) -> bool {
        self.text(path).is_some()
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String>;

    fn candidates(&self, base: &str) -> Vec<String>;

    fn tables(&self) -> Vec<String> {
        super::retired::layers()
    }
}

pub fn package() -> String {
    format!("@{}/sdk", brand::COMPANY.to_lowercase())
}

pub fn sdk_path(spec: &str) -> Option<String> {
    let package = package();
    let rest = spec.strip_prefix(package.as_str()).or_else(|| spec.strip_prefix("sdk"))?;
    if rest.is_empty() {
        return Some("sdk".to_owned());
    }
    rest.strip_prefix('/').filter(|rest| !rest.is_empty()).map(|rest| format!("sdk/{rest}"))
}

pub fn shared_path(spec: &str) -> Option<String> {
    let Some(rest) = spec.strip_prefix(STEPS) else { return sdk_path(spec) };
    if rest.is_empty() {
        return Some(format!("{STEPS}/index"));
    }
    rest.strip_prefix('/').filter(|rest| !rest.is_empty()).map(|_| spec.to_owned())
}

fn missing(spec: &str, from: &str, sdk: bool, content: bool) -> String {
    let unfound = format!("the import {spec} of {from} was not found");
    let part = match sdk_path(spec) {
        Some(_) if !sdk => super::SDK,
        None if !content && shared_path(spec).is_some() => super::CONTENT,
        _ => return unfound,
    };
    format!("{unfound}: {}", super::missing(part))
}

pub struct Walk<'a> {
    source: &'a dyn Source,
    retired: Vec<super::retired::Retired>,
    moved: Vec<super::moved::Moved>,
    seen: BTreeSet<String>,
    modules: Vec<(String, String)>,
}

impl std::fmt::Debug for Walk<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Walk").field("seen", &self.seen).finish_non_exhaustive()
    }
}

impl<'a> Walk<'a> {
    pub fn new(source: &'a dyn Source) -> Self {
        let tables = source.tables();
        Self {
            source,
            retired: tables.iter().flat_map(|text| super::retired::parse(text)).collect(),
            moved: tables.iter().flat_map(|text| super::moved::parse(text)).collect(),
            seen: BTreeSet::new(),
            modules: Vec::new(),
        }
    }

    pub fn resolve(&self, from: &str, spec: &str, names: &[String]) -> Result<String, String> {
        let base = self.source.base(from, spec)?;
        let candidates = self.source.candidates(&base);
        let exists = |candidate: &str| self.source.exists(candidate);
        let found = super::retired::resolve(&self.retired, &candidates, &exists, from)
            .ok_or_else(|| missing(spec, from, super::sdk_installed(), super::content_installed()))?;
        Ok(super::moved::bridged(&self.moved, &found, names, from, &exists))
    }

    pub fn visit(&mut self, path: &str) -> Result<(), String> {
        if !self.seen.insert(path.to_owned()) {
            return Ok(());
        }
        if let Some(bridge) = super::moved::bridge(&self.moved, path) {
            let bridge = bridge?;
            self.visit(&bridge.from)?;
            self.visit(&bridge.to)?;
            self.modules.push((path.to_owned(), bridge.code));
            return Ok(());
        }
        let text = self.source.text(path).ok_or_else(|| format!("the module {path} was not found"))?;
        let (code, imports) = compile_named(path, &text, |spec, names| self.resolve(path, spec, names))?;
        for import in imports {
            self.visit(&import)?;
        }
        self.modules.push((path.to_owned(), code));
        Ok(())
    }

    pub fn modules(self) -> Vec<(String, String)> {
        self.modules
    }
}

pub(crate) struct Layered<'a> {
    pub(crate) folder: Option<&'a Path>,
    pub(crate) entry: Option<(&'a str, &'a str)>,
}

impl Source for Layered<'_> {
    fn text(&self, path: &str) -> Option<String> {
        if let Some((entry, text)) = self.entry
            && entry == path
        {
            return Some(text.to_owned());
        }
        if on_disk(path) {
            return std::fs::read_to_string(path).ok();
        }
        super::user_text(self.folder, path).or_else(|| super::builtin_text(path))
    }

    fn exists(&self, path: &str) -> bool {
        if self.entry.is_some_and(|(entry, _)| entry == path) {
            return true;
        }
        if on_disk(path) {
            return Path::new(path).is_file();
        }
        super::shipped(path).is_some()
            || self.folder.and_then(|folder| super::override_path(folder, path)).is_some_and(|file| file.is_file())
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        if spec.starts_with("./") || spec.starts_with("../") {
            let parent = Path::new(from).parent().unwrap_or(Path::new(""));
            let joined = parent.join(spec);
            let base = if on_disk(from) { absolute(&joined) } else { normalized(&joined) };
            base.ok_or_else(|| format!("the import {spec} leaves the content folder"))
        } else if let Some(path) = shared_path(spec) {
            Ok(path)
        } else {
            Err(format!("the import {spec} is neither the sdk, the steps nor a relative path"))
        }
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        ENDINGS
            .iter()
            .map(|ending| format!("{base}{ending}"))
            .filter(|candidate| candidate.ends_with(".ts") || candidate.ends_with(".js"))
            .collect()
    }
}

pub fn modules_in(folder: Option<&Path>, entry: &str) -> Result<Vec<(String, String)>, String> {
    super::graphs::kept(&Layered { folder, entry: None }, folder, entry, None)
}

fn layer_roots(folder: Option<&Path>) -> Vec<PathBuf> {
    let live = (super::mode() == super::Mode::Live).then(|| super::live_root().to_path_buf());
    folder.map(Path::to_path_buf).into_iter().chain(super::links().iter().cloned()).chain(live).chain(super::base_layers().iter().map(|layer| layer.root.clone())).chain(super::repository_roots()).collect()
}

fn content_path(folder: Option<&Path>, file: &Path) -> Option<String> {
    let file = std::fs::canonicalize(file).ok()?;
    layer_roots(folder).iter().find_map(|root| {
        let root = std::fs::canonicalize(root).ok()?;
        file.strip_prefix(root).ok().and_then(normalized).filter(|path| !path.is_empty())
    })
}

pub(crate) fn entry_of(folder: Option<&Path>, entry: &str) -> Result<String, String> {
    let path = Path::new(entry);
    if !path.is_absolute() {
        return Ok(entry.to_owned());
    }
    content_path(folder, path)
        .or_else(|| absolute(path))
        .ok_or_else(|| format!("the module {entry} is not a plain path"))
}

pub fn modules_at(folder: Option<&Path>, entry: &str) -> Result<(String, Vec<(String, String)>), String> {
    let entry = entry_of(folder, entry)?;
    let modules = modules_in(folder, &entry)?;
    Ok((entry, modules))
}

pub fn modules_with(folder: Option<&Path>, entry: &str, text: &str) -> Result<(String, Vec<(String, String)>), String> {
    let entry = entry_of(folder, entry)?;
    let source = Layered { folder, entry: Some((&entry, text)) };
    let modules = super::graphs::kept(&source, folder, &entry, Some(text))?;
    Ok((entry, modules))
}

pub fn exported_with(folder: Option<&Path>, path: &str, text: &str, export: &str) -> Result<serde_json::Value, String> {
    let (entry, modules) = modules_with(folder, path, text)?;
    script::exported_in(&modules, &entry, export)
}

pub fn exports_with(folder: Option<&Path>, path: &str, text: &str, export: &str) -> bool {
    modules_with(folder, path, text).is_ok_and(|(entry, modules)| script::exports_in(&modules, &entry, export))
}

pub fn modules(entry: &str) -> Result<Vec<(String, String)>, String> {
    modules_in(super::folder().as_deref(), entry)
}

pub(crate) fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')) {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, found);
        } else if let Ok(relative) = path.strip_prefix(root)
            && !super::is_test(&path)
        {
            found.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn listed_in(folder: Option<&Path>, prefix: &str) -> Vec<String> {
    let mut all: BTreeSet<String> =
        super::paths().into_iter().filter(|path| path.starts_with(prefix)).map(str::to_owned).collect();
    all.extend(super::place::live_paths(prefix));
    if let Some(folder) = folder {
        let mut found = Vec::new();
        walk(folder, &folder.join(prefix), &mut found);
        all.extend(found);
    }
    all.into_iter().collect()
}

pub fn listed(prefix: &str) -> Vec<String> {
    listed_in(super::folder().as_deref(), prefix)
}

pub fn bytes_in(folder: Option<&Path>, path: &str) -> Option<Vec<u8>> {
    let mine = folder.and_then(|folder| super::override_path(folder, path)).and_then(|file| std::fs::read(file).ok());
    mine.or_else(|| super::shipped(path).map(std::borrow::Cow::into_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, path: &str, text: &str) {
        let file = folder.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }

    #[test]
    fn an_import_of_a_part_that_is_not_installed_says_which_one() {
        let told = |spec: &str, sdk, content| missing(spec, "workflows/a.ts", sdk, content);
        assert!(told("sdk/flow.js", false, true).contains("--path sdk"));
        assert!(told("workflows/steps", true, false).contains("--path content"));
        for (spec, sdk, content) in [("sdk/flow.js", true, false), ("workflows/steps", false, true), ("./flow.js", false, false)] {
            assert!(told(spec, sdk, content).ends_with("was not found"), "{spec}");
        }
    }

    #[test]
    fn a_module_brings_its_relative_and_sdk_imports_before_itself() {
        let folder = tempfile::tempdir().expect("folder");
        write(folder.path(), "sdk/zz/help.ts", "export const two: number = 2;\n");
        write(
            folder.path(),
            "things/a/lib.ts",
            "import { two } from \"sdk/zz/help.ts\";\nexport const three = two + 1;\n",
        );
        write(folder.path(), "things/a/index.ts", "import { three } from \"./lib\";\nexport const four = three + 1;\n");
        let found = modules_in(Some(folder.path()), "things/a/index.ts").expect("modules");
        let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["sdk/zz/help.ts", "things/a/lib.ts", "things/a/index.ts"]);
        assert!(found[2].1.contains("\"things/a/lib.ts\""), "{}", found[2].1);
        assert!(listed_in(Some(folder.path()), "things/").contains(&"things/a/index.ts".to_owned()));
    }

    #[test]
    fn an_import_outside_the_folder_or_of_a_package_is_refused() {
        let folder = tempfile::tempdir().expect("folder");
        write(folder.path(), "things/b.ts", "import x from \"../../etc\";\nexport default x;\n");
        write(folder.path(), "things/c.ts", "import x from \"left-pad\";\nexport default x;\n");
        assert!(modules_in(Some(folder.path()), "things/b.ts").is_err());
        assert!(modules_in(Some(folder.path()), "things/c.ts").is_err());
    }
}
