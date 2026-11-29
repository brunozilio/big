use std::path::Path;

use serde_json::{Map, Value, json};

use crate::Provider;
use crate::scripted::{ENTRY, FOLDER, ScriptedProvider, section_of};

const FIXTURE: &str = r#"export const config = {
  greeting: { default: "hello", description: "What the name starts with" },
  port: { default: "0" },
};
export function provider(_args, ctx) {
  return { id: "fixture-subscription", name: `${ctx.config.greeting} ${ctx.config.port} ${ctx.config.extra ?? "none"}` };
}
"#;

fn shipped() -> Vec<String> {
    let entries = content::listed_in(None, FOLDER);
    let named = entries.iter().filter_map(|path| path.strip_prefix(FOLDER)?.strip_suffix(&format!("/{ENTRY}")));
    named.filter(|name| !name.contains('/')).map(str::to_owned).collect()
}

fn fixture(root: &Path) -> String {
    let folder = root.join(FOLDER).join("fixture");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(folder.join(ENTRY), FIXTURE).unwrap_or_else(|error| panic!("{error}"));
    format!("{FOLDER}fixture/{ENTRY}")
}

fn loaded(text: &'static str) -> Result<ScriptedProvider, String> {
    let root = scratch_root();
    let entry = fixture(&root);
    let given = move |section: &str| content::config::with_text(Map::new(), section, text);
    let loaded = ScriptedProvider::load_with(Some(&root), &entry, &given);
    let _ = std::fs::remove_dir_all(&root);
    loaded
}

fn scratch_root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("configured-{}", uuid::Uuid::new_v4()))
}

#[test]
fn no_shipped_provider_gets_a_platform_section_and_each_declares_its_own() {
    let names = shipped();
    assert!(names.len() >= 6, "{names:?}");
    for name in &names {
        assert!(brand::section(name).is_empty(), "config.toml still has a [{name}] section");
        assert!(content::config::built(&section_of(name)).is_empty(), "config.toml overrides [{}]", section_of(name));
        let provider = ScriptedProvider::load_in(None, &format!("{FOLDER}{name}/{ENTRY}"))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let settings = provider.settings().as_object().cloned().unwrap_or_default();
        assert!(!settings.is_empty(), "{name} declares no config");
        if let Some(port) = settings.get("callback_port").and_then(Value::as_str) {
            assert!(port.parse::<u16>().is_ok(), "{name}: callback_port is not a port: {port}");
            let path = settings.get("callback_path").and_then(Value::as_str).unwrap_or_default();
            assert!(path.starts_with('/'), "{name}: callback_path {path}");
        }
    }
}

#[test]
fn a_declared_default_reaches_the_provider_and_its_llm_section_overrides_it() {
    let plain = loaded("[llm]\nshared_sign_in = \"service\"\n").unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(plain.name(), "hello 0 none");
    assert_eq!(plain.settings(), &json!({ "greeting": "hello", "port": "0" }));
    let text = "[llm]\ngreeting = \"ignored\"\n\n[llm.fixture]\ngreeting = \"hi\"\n";
    let overridden = loaded(text).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(overridden.name(), "hi 0 none");
}

#[test]
fn a_former_top_level_section_still_reaches_the_provider_and_its_llm_subtable_wins() {
    let former = loaded("[fixture]\ngreeting = \"old\"\nport = \"9\"\n").unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(former.name(), "old 9 none");
    let both = "[fixture]\ngreeting = \"old\"\nport = \"9\"\n\n[llm.fixture]\ngreeting = \"hi\"\n";
    assert_eq!(loaded(both).unwrap_or_else(|error| panic!("{error}")).name(), "hi 9 none");
}

#[test]
fn a_key_the_provider_does_not_declare_is_refused_with_its_section() {
    let refused = loaded("[llm.fixture]\nextra = \"x\"\n").err().unwrap_or_default();
    assert!(refused.starts_with("the [llm.fixture] section of config.toml"), "{refused}");
    assert!(refused.contains("`extra` is not one of the keys it reads (greeting, port)"), "{refused}");
}
