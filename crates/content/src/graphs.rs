use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use super::modules::{Source, Walk};

const MOST_KEPT: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Probe {
    Text(String, u64),
    Exists(String, bool),
}

struct Traced<'a> {
    source: &'a dyn Source,
    probes: RefCell<Vec<Probe>>,
}

impl Source for Traced<'_> {
    fn text(&self, path: &str) -> Option<String> {
        let text = self.source.text(path);
        self.probes.borrow_mut().push(Probe::Text(path.to_owned(), hashed(&text)));
        text
    }

    fn exists(&self, path: &str) -> bool {
        let found = self.source.exists(path);
        self.probes.borrow_mut().push(Probe::Exists(path.to_owned(), found));
        found
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        self.source.base(from, spec)
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        self.source.candidates(base)
    }

    fn tables(&self) -> Vec<String> {
        self.source.tables()
    }
}

#[derive(Clone)]
struct Graph {
    tables: u64,
    probes: Vec<Probe>,
    modules: Vec<(String, String)>,
}

fn hashed(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn graphs() -> &'static Mutex<HashMap<u64, Graph>> {
    static GRAPHS: OnceLock<Mutex<HashMap<u64, Graph>>> = OnceLock::new();
    GRAPHS.get_or_init(Default::default)
}

fn holds(source: &dyn Source, probes: &[Probe]) -> bool {
    probes.iter().all(|probe| match probe {
        Probe::Text(path, text) => hashed(&source.text(path)) == *text,
        Probe::Exists(path, found) => source.exists(path) == *found,
    })
}

fn compiled(source: &dyn Source, entries: &[&str], tables: u64) -> Result<Graph, String> {
    let traced = Traced { source, probes: RefCell::default() };
    let mut walk = Walk::new(&traced);
    for entry in entries {
        walk.visit(entry)?;
    }
    let modules = walk.modules();
    Ok(Graph { tables, probes: traced.probes.into_inner(), modules })
}

pub(crate) fn kept(
    source: &dyn Source,
    folder: Option<&Path>,
    entry: &str,
    given: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    keyed(source, hashed(&(folder, entry, given)), &[entry])
}

pub fn modules_from(
    source: &dyn Source,
    scope: &impl Hash,
    entries: &[&str],
) -> Result<Vec<(String, String)>, String> {
    keyed(source, hashed(&("from", hashed(scope), entries)), entries)
}

fn keyed(source: &dyn Source, key: u64, entries: &[&str]) -> Result<Vec<(String, String)>, String> {
    let tables = hashed(&source.tables());
    let known = graphs().lock().ok().and_then(|graphs| graphs.get(&key).cloned());
    if let Some(graph) = known.filter(|graph| graph.tables == tables)
        && holds(source, &graph.probes)
    {
        return Ok(graph.modules);
    }
    let graph = compiled(source, entries, tables)?;
    if let Ok(mut graphs) = graphs().lock() {
        if graphs.len() >= MOST_KEPT {
            graphs.clear();
        }
        graphs.insert(key, graph.clone());
    }
    Ok(graph.modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Counted {
        files: RefCell<HashMap<String, String>>,
        resolved: RefCell<usize>,
    }

    impl Source for Counted {
        fn text(&self, path: &str) -> Option<String> {
            self.files.borrow().get(path).cloned()
        }

        fn base(&self, from: &str, spec: &str) -> Result<String, String> {
            *self.resolved.borrow_mut() += 1;
            let parent = Path::new(from).parent().unwrap_or(Path::new(""));
            super::super::modules::normalized(&parent.join(spec)).ok_or_else(|| "outside".to_owned())
        }

        fn candidates(&self, base: &str) -> Vec<String> {
            vec![format!("{base}.js")]
        }
    }

    const ENTRY: &str = "zz-graph-cache/main.js";

    fn counted() -> Counted {
        let files = [
            (ENTRY, "import { a } from \"./a\";\nexport default a;\n"),
            ("zz-graph-cache/a.js", "export const a = 1;\n"),
        ];
        let files = files.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
        Counted { files: RefCell::new(files), resolved: RefCell::new(0) }
    }

    #[test]
    fn a_graph_is_compiled_once_until_one_of_its_files_changes_or_appears() {
        let source = counted();
        let first = kept(&source, None, ENTRY, None).expect("first");
        assert_eq!((first.len(), *source.resolved.borrow()), (2, 1));
        assert_eq!(kept(&source, None, ENTRY, None).expect("again"), first);
        assert_eq!(*source.resolved.borrow(), 1, "the kept graph comes back while its files hold");
        source.files.borrow_mut().insert("zz-graph-cache/a.js".to_owned(), "export const a = 2;\n".to_owned());
        let changed = kept(&source, None, ENTRY, None).expect("changed");
        assert!(changed[0].1.contains('2') && *source.resolved.borrow() == 2, "a changed file is compiled again");
        source.files.borrow_mut().remove("zz-graph-cache/a.js");
        assert!(kept(&source, None, ENTRY, None).is_err(), "a file that left is noticed");
        kept(&source, None, ENTRY, Some("given")).expect_err("the given text is its own key");
        assert_eq!(*source.resolved.borrow(), 4);
    }
}
