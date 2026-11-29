use std::path::{Component, Path, PathBuf};

use super::modules::Source;

pub type Graph = (String, Vec<(String, String)>);

const MARK: &str = "?layers=";
const ENTRY: &str = "&entry=";
const SPLIT: char = ',';
const NEAR: char = '@';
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

fn plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path.components().all(|part| matches!(part, Component::RootDir | Component::Prefix(_) | Component::Normal(_)))
}

fn relative(from: &Path, to: &Path) -> Option<String> {
    if !plain_absolute(from) || !plain_absolute(to) {
        return None;
    }
    let (from, to): (Vec<Component>, Vec<Component>) = (from.components().collect(), to.components().collect());
    let common = from.iter().zip(&to).take_while(|(one, other)| one == other).count();
    if common == 0 {
        return None;
    }
    let ups = std::iter::repeat_n(Some(".."), from.len() - common);
    let downs = to.get(common..).unwrap_or_default().iter().map(|part| part.as_os_str().to_str());
    let parts: Option<Vec<&str>> = ups.chain(downs).collect();
    parts.map(|parts| parts.join("/"))
}

fn rooted(base: &Path, relative: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        if part == ".." {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out
}

fn near_of(runs: &str) -> Option<&Path> {
    Path::new(runs).parent().filter(|base| plain_absolute(base))
}

fn root_encoded(near: Option<&Path>, root: &Path) -> String {
    let whole = encoded(&root.display().to_string());
    let close = near.and_then(|base| relative(base, root)).map(|rel| format!("{NEAR}{}", encoded(&rel)));
    close.filter(|close| close.len() < whole.len()).unwrap_or(whole)
}

fn root_decoded(near: Option<&Path>, root: &str) -> Option<PathBuf> {
    match root.strip_prefix(NEAR) {
        Some(rel) => Some(rooted(near?, &decoded(rel)?)),
        None => decoded(root).map(PathBuf::from),
    }
}

pub fn scoped(runs: &str, roots: &Roots, entry: &str) -> String {
    let near = near_of(runs);
    let roots: Vec<String> = roots.0.iter().map(|root| root_encoded(near, root)).collect();
    format!("{runs}{MARK}{}{ENTRY}{}", roots.join(&SPLIT.to_string()), encoded(entry))
}

pub fn unscoped(file: &str) -> &str {
    file.split_once(MARK).map_or(file, |(file, _)| file)
}

pub fn scope_of(file: &str) -> Option<(Roots, String)> {
    let (runs, rest) = file.split_once(MARK)?;
    let (roots, entry) = rest.split_once(ENTRY)?;
    let near = near_of(runs);
    let roots = roots.split(SPLIT).filter(|root| !root.is_empty()).map(|root| root_decoded(near, root));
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
        assert!(scope_of("builtin:a.js?layers=@..&entry=a.js").is_none(), "a near root needs a path on disk");
    }

    #[test]
    fn roots_near_the_file_are_written_from_it_and_read_back_whole() {
        let home = Path::new("/home/someone");
        let repo = home.join("src/loja/.zz");
        let far = PathBuf::from("/opt/zz-shared/layer");
        let roots = Roots(vec![repo.clone(), home.join(".zz/factory/acme"), home.join(".zz"), far.clone(), "rel/dir".into()]);
        let runs = repo.join("agents/zz.ts").display().to_string();
        let file = scoped(&runs, &roots, "agents/zz.ts");
        let (_, layers) = file.split_once(MARK).expect("layers");
        let (layers, _) = layers.split_once(ENTRY).expect("entry");
        let written: Vec<&str> = layers.split(SPLIT).collect();
        assert_eq!(written, vec!["@..", "@../../../../.zz/factory/acme", "@../../../../.zz", "/opt/zz-shared/layer", "rel/dir"]);
        assert_eq!(scope_of(&file), Some((roots, "agents/zz.ts".to_owned())));
        let odd = Roots(vec![home.join("a,b@c"), home.join("x/../y")]);
        let file = scoped(&runs, &odd, "agents/zz.ts");
        assert_eq!(scope_of(&file).map(|(roots, _)| roots), Some(odd));
        let builtin = scoped("builtin:agents/zz.ts", &Roots(vec![repo.clone()]), "agents/zz.ts");
        assert_eq!(scope_of(&builtin).map(|(roots, _)| roots), Some(Roots(vec![repo])));
    }
}
