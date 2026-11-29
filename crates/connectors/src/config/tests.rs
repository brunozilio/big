use serde_json::json;

use super::*;

fn given(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[test]
fn reading_the_repository_s_file_again_gives_what_was_built() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(FILE);
    assert_eq!(Configuration::built().with_file(&file), Configuration::built());
    assert!(!Configuration::built().section("connectors").is_empty());
}

#[test]
fn a_file_read_while_running_adds_sections_and_replaces_keys() {
    let text = "[newcomer]\nurl = \"https://example.test\" # where\npages = 3\n\n[connectors]\nmarker = \"other\"\n";
    let read = Configuration::built().with_text(text);
    assert_eq!(read.section("newcomer"), given(json!({ "url": "https://example.test", "pages": "3" })));
    assert_eq!(read.section("connectors")["marker"], "other");
    assert_eq!(read.section("connectors").len(), Configuration::built().section("connectors").len());
    let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-config.toml");
    assert_eq!(Configuration::built().with_file(&missing), Configuration::built());
}
