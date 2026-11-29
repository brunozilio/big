use std::path::Path;

use serde_json::json;

fn placed(folder: &Path, path: &str, text: &str) {
    let file = folder.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

const TABLE: &str = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;

#[test]
fn a_prompt_imports_a_helper_of_the_sdk_and_one_of_its_own() {
    let folder = tempfile::tempdir().expect("folder");
    placed(folder.path(), "prompts/zz-lib.js", "export const loud = (text) => text.toUpperCase();\n");
    placed(
        folder.path(),
        "prompts/zz.js",
        "import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"./zz-lib.js\";\nexport const name = loud(slugOf(\"Olá Mundo\"));\nexport default (ctx) => `${name} ${ctx.word}`;\n",
    );
    let data = json!({ "word": "oi" });
    assert_eq!(super::render_in(Some(folder.path()), "prompts/zz.js", &data), "OLA-MUNDO oi");
    assert_eq!(super::value_in(Some(folder.path()), "prompts/zz.js", "name"), Some(json!("OLA-MUNDO")));
    placed(folder.path(), "prompts/zz-lib.js", "export const loud = (text) => text + \"!\";\n");
    assert_eq!(super::render_in(Some(folder.path()), "prompts/zz.js", &data), "ola-mundo! oi", "a changed helper is read");
    let given = "import { loud } from \"../prompts/zz-lib.js\";\nexport const said = loud(\"a\");\n";
    assert_eq!(super::exported_with(Some(folder.path()), "safety/zz.ts", given, "said"), Ok(json!("a!")));
    assert!(super::exports_with(Some(folder.path()), "safety/zz.ts", given, "said"));
}

#[test]
fn a_prompt_importing_a_retired_path_and_a_moved_name_reads_through_both() {
    let folder = tempfile::tempdir().expect("folder");
    placed(folder.path(), super::retired::TABLE, TABLE);
    placed(folder.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
    placed(folder.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
    placed(
        folder.path(),
        "prompts/zz.js",
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";\nexport const shown = slugOf(\"A B\") + moved + kept;\nexport default () => shown;\n",
    );
    assert_eq!(super::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    assert_eq!(super::render("prompts/zz.js", &json!({})), "a-bmovedkept");
    assert_eq!(super::value("prompts/zz.js", "shown"), Some(json!("a-bmovedkept")));
    assert!(super::exports("prompts/zz.js", "shown"));
}
