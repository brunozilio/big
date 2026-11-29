use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use crate::moved::BRIDGE;

const TABLE: &str =
    r#"{ "schema_version": 1, "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;

const FILES: [(&str, &str); 4] = [
    ("sdk/zz/old.js", "export default \"rotulado\";\nexport const kept = 1;\n"),
    ("sdk/zz/new.js", "export const moved = 2;\n"),
    ("things/all.ts", "export * from \"sdk/zz/old.js\";\n"),
    ("things/some.ts", "export { moved as made, kept } from \"sdk/zz/old.js\";\n"),
];

struct Nothing;

impl script::Host for Nothing {
    fn call(&self, function: &str, _: Value) -> Result<Value, String> {
        Err(format!("{function} is not offered here"))
    }
}

fn loaded(source: &str) -> (Vec<String>, Value) {
    let folder = tempfile::tempdir().expect("folder");
    let files = FILES.iter().copied().chain([(crate::retired::TABLE, TABLE), ("things/entry.ts", source)]);
    for (path, text) in files {
        write(folder.path(), path, text);
    }
    assert_eq!(crate::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let modules = crate::modules_in(Some(folder.path()), "things/entry.ts").expect("the module loads");
    let ids = modules.iter().map(|(id, _)| id.clone()).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let limit = script::Limit::Wall(Duration::from_secs(5));
    let ran = script::run_modules(&modules, "things/entry.ts", "answer", &[], Arc::new(Nothing), stop, limit);
    (ids, ran.expect("the module runs"))
}

fn write(folder: &Path, path: &str, text: &str) {
    let file = folder.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

fn bridged(ids: &[String]) -> Vec<&String> {
    ids.iter().filter(|id| id.starts_with(BRIDGE)).collect()
}

#[test]
fn a_named_import_of_a_name_that_moved_goes_through_the_bridge() {
    let (ids, answer) =
        loaded("import { moved, kept } from \"sdk/zz/old.js\";\nexport const answer = [moved, kept];\n");
    assert_eq!(answer, json!([2, 1]));
    assert_eq!(bridged(&ids), [&format!("{BRIDGE}sdk/zz/old.js?moved")]);
}

#[test]
fn a_namespace_import_sees_the_names_that_moved() {
    let (ids, answer) =
        loaded("import * as old from \"sdk/zz/old.js\";\nexport const answer = [old.moved, old.kept];\n");
    assert_eq!(answer, json!([2, 1]));
    assert_eq!(bridged(&ids).len(), 1, "{ids:?}");
}

#[test]
fn a_module_that_reexports_one_whose_names_moved_passes_them_on() {
    let source = "import * as all from \"./all.ts\";\nimport { made, kept } from \"./some.ts\";\nexport const answer = [all.moved, made, kept, all.kept];\n";
    let (ids, answer) = loaded(source);
    assert_eq!(answer, json!([2, 2, 1, 1]));
    assert_eq!(bridged(&ids), [&format!("{BRIDGE}sdk/zz/old.js?moved")], "both reexports share one bridge");
}

#[test]
fn a_default_and_a_namespace_import_together_keep_the_default() {
    let (ids, answer) =
        loaded("import label, * as old from \"sdk/zz/old.js\";\nexport const answer = [label, old.moved, old.kept];\n");
    assert_eq!(answer, json!(["rotulado", 2, 1]));
    assert!(bridged(&ids).iter().all(|id| id.contains("default")), "{ids:?}");
}

#[test]
fn an_import_without_moved_names_is_left_alone() {
    let (ids, answer) =
        loaded("import label, { kept } from \"sdk/zz/old.js\";\nexport const answer = [label, kept];\n");
    assert_eq!(answer, json!(["rotulado", 1]));
    assert!(bridged(&ids).is_empty(), "{ids:?}");
}
