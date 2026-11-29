use std::path::Path;
use std::sync::Arc;

use crate::bundle::bundle;
use crate::resources::Resources;

fn placed(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

struct Layered {
    repo: tempfile::TempDir,
    user: tempfile::TempDir,
}

impl Layered {
    fn new() -> Layered {
        Layered { repo: tempfile::tempdir().expect("repo"), user: tempfile::tempdir().expect("user") }
    }

    fn resources(&self) -> Resources {
        let builtin: crate::resources::Builtin = Arc::new(content::builtin_text);
        Resources::new(Some(self.repo.path().to_path_buf()), Some(self.user.path().to_path_buf()), builtin)
    }
}

fn front(resources: &Resources, name: &str) -> (serde_json::Value, String) {
    let found = resources.agent(name).expect("the agent loads");
    let header = agent_engine::tools::agent_file::header(&found.text);
    let body = found.text.rsplit("\n---\n").next().unwrap_or_default().to_owned();
    (header, body)
}

#[test]
fn an_agent_of_a_resource_layer_imports_the_sdk_and_a_helper_of_another_layer() {
    let layers = Layered::new();
    placed(layers.user.path(), "agents/lib/naming.ts", "export const loud = (text: string): string => text.toUpperCase();\n");
    placed(
        layers.repo.path(),
        "agents/zz.ts",
        "import { slugOf } from \"sdk/flow.js\";\nimport { loud } from \"./lib/naming\";\nexport const spec = { name: slugOf(\"Guarda Costas\") };\nexport default loud(slugOf(\"Olá Mundo\"));\n",
    );
    let (header, body) = front(&layers.resources(), "zz");
    assert_eq!((header["name"].as_str(), body.as_str()), (Some("guarda-costas"), "OLA-MUNDO"));
    placed(layers.repo.path(), "agents/lib/naming.ts", "export const loud = (text: string): string => text + \"!\";\n");
    let (_, body) = front(&layers.resources(), "zz");
    assert_eq!(body, "ola-mundo!", "a helper put in a higher layer is read at once");
}

#[test]
fn an_agent_of_a_resource_layer_importing_a_retired_path_and_a_moved_name_reads_through_both() {
    let table = r#"{ "schema_version": 1,
  "imports": [{ "from": "sdk/old/flow.js", "to": "sdk/flow.js" }],
  "exports": [{ "from": "sdk/zz/old.js", "to": "sdk/zz/new.js", "names": ["moved"] }] }"#;
    let _folder = super::retired::with_table(table);
    let layers = Layered::new();
    placed(layers.user.path(), "sdk/zz/old.js", "export const kept = \"kept\";\n");
    placed(layers.user.path(), "sdk/zz/new.js", "export const moved = \"moved\";\n");
    placed(
        layers.repo.path(),
        "agents/zz.ts",
        "import { slugOf } from \"sdk/old/flow\";\nimport { moved, kept } from \"sdk/zz/old.js\";\nexport const spec = { name: slugOf(\"A B\") };\nexport default moved + kept;\n",
    );
    let (header, body) = front(&layers.resources(), "zz");
    assert_eq!((header["name"].as_str(), body.as_str()), (Some("a-b"), "movedkept"));
}

#[test]
fn the_bundle_is_kept_until_a_file_it_read_changes_or_one_appears_in_a_higher_layer() {
    let layers = Layered::new();
    let workflow = "import { workflow } from \"sdk\";\nimport { named } from \"./lib/name\";\nexport default workflow({ name: named, steps: [] });\n";
    placed(layers.repo.path(), "workflows/zz.ts", workflow);
    placed(layers.user.path(), "workflows/lib/name.ts", "export const named = \"one\";\n");
    let first = bundle(&layers.resources(), "workflows/zz.ts").expect("bundle");
    assert_eq!(bundle(&layers.resources(), "workflows/zz.ts").expect("again"), first);
    let named = |bundle: &crate::bundle::Bundle| {
        bundle.modules.iter().find(|(path, _)| path == "workflows/lib/name.ts").map(|(_, code)| code.clone())
    };
    assert!(named(&first).is_some_and(|code| code.contains("one")));
    placed(layers.user.path(), "workflows/lib/name.ts", "export const named = \"two\";\n");
    let changed = bundle(&layers.resources(), "workflows/zz.ts").expect("changed");
    assert!(named(&changed).is_some_and(|code| code.contains("two")), "a changed file is read again");
    placed(layers.repo.path(), "workflows/lib/name.ts", "export const named = \"three\";\n");
    let shadowed = bundle(&layers.resources(), "workflows/zz.ts").expect("shadowed");
    assert!(named(&shadowed).is_some_and(|code| code.contains("three")), "a file in a higher layer wins at once");
}
