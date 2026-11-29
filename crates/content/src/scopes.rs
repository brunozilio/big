use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use super::modules::Source;

pub type Shared = Arc<dyn Source + Send + Sync>;

pub type Graph = (String, Vec<(String, String)>);

const MARK: &str = "?layers=";
const ENTRY: &str = "&entry=";
const MOST_KEPT: usize = 64;

fn sources() -> &'static Mutex<HashMap<u64, Shared>> {
    static SOURCES: OnceLock<Mutex<HashMap<u64, Shared>>> = OnceLock::new();
    SOURCES.get_or_init(Default::default)
}

pub fn scoped(runs: &str, scope: &impl Hash, entry: &str, source: Shared) -> String {
    let mut hasher = DefaultHasher::new();
    scope.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(mut sources) = sources().lock() {
        if sources.len() >= MOST_KEPT && !sources.contains_key(&key) {
            sources.clear();
        }
        sources.insert(key, source);
    }
    format!("{runs}{MARK}{key:016x}{ENTRY}{entry}")
}

pub fn unscoped(file: &str) -> &str {
    file.split_once(MARK).map_or(file, |(file, _)| file)
}

pub fn scoped_modules(file: &str) -> Option<Result<Graph, String>> {
    let (_, rest) = file.split_once(MARK)?;
    let (key, entry) = rest.split_once(ENTRY)?;
    let key = u64::from_str_radix(key, 16).ok()?;
    let source = sources().lock().ok()?.get(&key).cloned()?;
    let modules = super::modules_from(source.as_ref(), &("scoped", key), &[entry]);
    Some(modules.map(|modules| (entry.to_owned(), modules)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    struct Files(HashMap<String, String>);

    impl Source for Files {
        fn text(&self, path: &str) -> Option<String> {
            self.0.get(path).cloned()
        }

        fn base(&self, from: &str, spec: &str) -> Result<String, String> {
            let parent = Path::new(from).parent().unwrap_or(Path::new(""));
            super::super::normalized(&parent.join(spec)).ok_or_else(|| "outside".to_owned())
        }

        fn candidates(&self, base: &str) -> Vec<String> {
            vec![format!("{base}.js")]
        }

        fn tables(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_scoped_file_reads_its_imports_through_the_source_it_was_kept_with() {
        let files = [("zz/agent.js", "export { a } from \"./lib/a\";\n"), ("zz/lib/a.js", "export const a = 1;\n")];
        let files = files.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
        let source: Shared = Arc::new(Files(files));
        let runs = scoped("/disk/zz/agent.js", &"zz-scope", "zz/agent.js", source);
        assert!(runs.starts_with("/disk/zz/agent.js?layers="), "{runs}");
        assert_eq!(unscoped(&runs), "/disk/zz/agent.js");
        assert_eq!(unscoped("/disk/plain.js"), "/disk/plain.js");
        let (entry, modules) = scoped_modules(&runs).expect("kept").expect("modules");
        let names: Vec<&str> = modules.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!((entry.as_str(), names), ("zz/agent.js", vec!["zz/lib/a.js", "zz/agent.js"]));
        assert!(scoped_modules("/disk/plain.js").is_none(), "a plain path is read from disk");
        assert!(scoped_modules("/disk/a.js?layers=00000000000000ff&entry=a.js").is_none(), "an unknown scope too");
    }
}
