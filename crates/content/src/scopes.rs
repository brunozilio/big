use std::path::{Path, PathBuf};

use super::modules::Source;

pub type Graph = (String, Vec<(String, String)>);

const MARK: &str = "?layers=";
const ENTRY: &str = "&entry=";
const SPLIT: char = ',';
const SDK: &str = "sdk";
const OVERRIDABLE: [&str; 2] = ["steps/", "views/"];
const SCRIPT_EXTENSIONS: [&str; 2] = ["ts", "js"];

pub fn layer_aliases(path: &str) -> Vec<&str> {
    let alias = path.strip_prefix("sdk/").filter(|rest| OVERRIDABLE.iter().any(|dir| rest.starts_with(dir)));
    [Some(path), alias].into_iter().flatten().collect()
}

pub fn script_candidates(base: &str) -> Vec<String> {
    let named = Path::new(base).extension().is_some_and(|ext| ext == "ts" || ext == "js" || ext == "mjs");
    if named {
        return vec![base.to_owned()];
    }
    let mut candidates: Vec<String> = SCRIPT_EXTENSIONS.iter().map(|ext| format!("{base}.{ext}")).collect();
    candidates.extend(SCRIPT_EXTENSIONS.iter().map(|ext| format!("{base}/index.{ext}")));
    candidates
}

pub fn layer_base(from: &str, spec: &str) -> Result<String, String> {
    if spec.starts_with("./") || spec.starts_with("../") {
        let folder = Path::new(from).parent().unwrap_or(Path::new(""));
        super::normalized(&folder.join(spec)).ok_or_else(|| format!("the import {spec} leaves the resource folders"))
    } else if let Some(path) = super::sdk_path(spec) {
        Ok(path)
    } else {
        Err(format!("the import {spec} is not the sdk nor a relative path"))
    }
}

pub fn layer_candidates(base: &str) -> Vec<String> {
    if base == SDK { script_candidates("sdk/index") } else { script_candidates(base) }
}

pub fn layer_tables<'a>(dirs: impl Iterator<Item = &'a Path>) -> Vec<String> {
    let layered = dirs.filter_map(|dir| super::user_text(Some(dir), super::retired::TABLE));
    layered.chain(super::retired::layers()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Roots(pub Vec<PathBuf>);

impl Source for Roots {
    fn text(&self, path: &str) -> Option<String> {
        let aliases = layer_aliases(path);
        let layered =
            self.0.iter().find_map(|dir| aliases.iter().find_map(|candidate| super::user_text(Some(dir), candidate)));
        layered.or_else(|| super::builtin_text(path))
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        layer_base(from, spec)
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        layer_candidates(base)
    }

    fn tables(&self) -> Vec<String> {
        layer_tables(self.0.iter().map(PathBuf::as_path))
    }
}

fn encoded(text: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-~".contains(&byte);
    text.bytes().map(|byte| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}

fn decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(byte);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn scoped(runs: &str, roots: &Roots, entry: &str) -> String {
    let roots: Vec<String> = roots.0.iter().map(|root| encoded(&root.display().to_string())).collect();
    format!("{runs}{MARK}{}{ENTRY}{}", roots.join(&SPLIT.to_string()), encoded(entry))
}

pub fn unscoped(file: &str) -> &str {
    file.split_once(MARK).map_or(file, |(file, _)| file)
}

pub fn scope_of(file: &str) -> Option<(Roots, String)> {
    let (_, rest) = file.split_once(MARK)?;
    let (roots, entry) = rest.split_once(ENTRY)?;
    let roots = roots.split(SPLIT).filter(|root| !root.is_empty()).map(|root| decoded(root).map(PathBuf::from));
    Some((Roots(roots.collect::<Option<Vec<_>>>()?), decoded(entry)?))
}

pub fn scoped_modules(file: &str) -> Option<Result<Graph, String>> {
    let (roots, entry) = scope_of(file)?;
    let modules = super::modules_from(&roots, &("scoped", &roots), &[entry.as_str()]);
    Some(modules.map(|modules| (entry, modules)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(dir: &Path, path: &str, text: &str) {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }

    #[test]
    fn a_scoped_file_names_its_layers_so_any_process_rebuilds_them() {
        let upper = tempfile::tempdir().expect("upper");
        let lower = tempfile::tempdir().expect("lower");
        let odd = lower.path().join("a b,c&entry=d#e%f");
        placed(upper.path(), "agents/zz.js", "export { a } from \"./lib/a\";\n");
        placed(&odd, "agents/lib/a.js", "export const a = 1;\n");
        let roots = Roots(vec![upper.path().to_path_buf(), odd.clone()]);
        let disk = upper.path().join("agents/zz.js").display().to_string();
        let runs = scoped(&disk, &roots, "agents/zz.js");
        assert!(runs.starts_with(&format!("{disk}?layers=")), "{runs}");
        assert!(!runs.contains('#'), "{runs}");
        assert_eq!(unscoped(&runs), disk);
        assert_eq!(unscoped("/disk/plain.js"), "/disk/plain.js");
        assert_eq!(scope_of(&runs), Some((roots, "agents/zz.js".to_owned())));
        let (entry, modules) = scoped_modules(&runs).expect("scoped").expect("modules");
        let names: Vec<&str> = modules.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!((entry.as_str(), names), ("agents/zz.js", vec!["agents/lib/a.js", "agents/zz.js"]));
        assert!(scoped_modules("/disk/plain.js").is_none(), "a plain path is read from disk");
        assert!(scope_of("/disk/a.js?layers=%zz&entry=a.js").is_none(), "a broken scope is not guessed");
    }
}
