use serde_json::json;

use super::*;

fn given(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[test]
fn a_section_read_from_text_keeps_its_own_keys_and_not_those_of_its_subtables() {
    let text = "[llm]\nshared = \"service\" # who\n\n[llm.fixture]\ngreeting = \"hi\"\n\n[llm]\nmore = \"1\"\n";
    assert_eq!(with_text(Map::new(), "llm", text), given(json!({ "shared": "service", "more": "1" })));
    assert_eq!(with_text(built("server"), "llm.fixture", text)["greeting"], "hi");
    assert_eq!(with_text(Map::new(), "llm.fixture", text).len(), 1);
    let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-config.toml");
    assert_eq!(with_file(built("server"), "server", &missing), built("server"));
}

#[test]
fn the_schema_types_fills_defaults_and_keeps_the_text_of_plain_fields() {
    let schema = json!({
        "url": { "required": true },
        "pages": { "type": "integer", "default": 10 },
        "ratio": { "type": "number" },
        "on": { "type": "boolean", "default": "false" },
        "tags": { "type": "list", "choices": ["a", "b"] },
        "note": {}
    });
    let read = applied("x", &schema, &given(json!({ "url": "u", "ratio": "0.5", "tags": "a b" })));
    let wanted = json!({ "url": "u", "pages": 10, "ratio": 0.5, "on": false, "tags": ["a", "b"] });
    assert_eq!(read, Ok(given(wanted)));
    let typed = applied("x", &schema, &given(json!({ "url": "u", "pages": "7", "on": true, "tags": ["b"] })));
    assert_eq!(typed.map(|read| (read["pages"].clone(), read["on"].clone())), Ok((json!(7), json!(true))));
}

#[test]
fn a_section_that_breaks_the_schema_says_every_problem_at_once() {
    let schema =
        json!({ "url": { "required": true }, "pages": { "type": "integer" }, "mode": { "choices": ["fast", "slow"] } });
    let refused = applied("x", &schema, &given(json!({ "pages": "many", "mode": "odd", "uri": "u" })));
    let refused = refused.err().unwrap_or_default();
    assert!(refused.starts_with("the [x] section of config.toml"), "{refused}");
    for problem in [
        "`url` is required",
        "`pages` must be a whole number, not \"many\"",
        "`mode` is `odd`, not one of fast, slow",
        "`uri` is not one of the keys it reads (mode, pages, url)",
    ] {
        assert!(refused.contains(problem), "{problem} in {refused}");
    }
}

#[test]
fn a_schema_that_does_not_read_is_the_connector_s_fault() {
    let unknown = applied("x", &json!({ "url": { "type": "date" } }), &Map::new()).err().unwrap_or_default();
    assert!(unknown.starts_with("x: the `config` export is not a valid configuration schema"), "{unknown}");
    let typo = applied("x", &json!({ "url": { "requried": true } }), &Map::new()).err().unwrap_or_default();
    assert!(typo.contains("requried"), "{typo}");
    let wrong = applied("x", &json!({ "pages": { "type": "integer", "default": "ten" } }), &Map::new());
    assert!(wrong.err().unwrap_or_default().contains("the default of the `config` schema is wrong"));
}

#[test]
fn without_a_section_every_kind_takes_the_declared_default_and_a_section_overrides_it() {
    let schema = json!({
        "url": { "required": true, "default": "https://a.test" },
        "pages": { "type": "integer", "default": "10" },
        "ratio": { "type": "number", "default": 0.5 },
        "on": { "type": "boolean", "default": true },
        "tags": { "type": "list", "default": ["a", "b"] },
        "words": { "type": "list", "default": "x y" }
    });
    let defaults = json!({
        "url": "https://a.test", "pages": 10, "ratio": 0.5, "on": true, "tags": ["a", "b"], "words": ["x", "y"]
    });
    assert_eq!(applied("x", &schema, &Map::new()), Ok(given(defaults)));
    let section = with_text(Map::new(), "x", "[x]\nratio = \"1.5\"\ntags = \"c\"\n[x.y]\npages = \"2\"\n");
    let read = applied("x", &schema, &section).unwrap_or_default();
    assert_eq!((read["ratio"].clone(), read["tags"].clone(), read["pages"].clone()), (json!(1.5), json!(["c"]), json!(10)));
}

#[test]
fn a_namespaced_name_reads_its_subtable_over_a_former_section_that_is_not_the_platform_s() {
    let text = "[space.thing]\nurl = \"new\"\n\n[thing]\nurl = \"old\"\npages = 2\n\n[server]\nurl = \"platform\"\n";
    let read = |section: &str| with_text(Map::new(), section, text);
    assert_eq!(namespaced(&read, "space", "thing"), given(json!({ "url": "new", "pages": "2" })));
    assert_eq!(namespaced(&read, "other", "thing"), given(json!({ "url": "old", "pages": "2" })));
    assert!(platform("server") && !platform("thing"));
    assert_eq!(namespaced(&read, "space", "server"), Map::new());
    assert_eq!(former(Map::new(), "space", "thing"), Map::new());
    assert_eq!(subtable("space", "thing"), "space.thing");
}
