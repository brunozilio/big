use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::Tool;

pub const CALL: &str = "call";

const FRESH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Traits {
    pub path_argument: Option<String>,
    pub partial: Vec<String>,
    pub kept_whole: bool,
    pub reader: Option<Reader>,
    pub away: Option<Away>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    There,
    Off,
}

impl Away {
    fn of(spec: &Value) -> Option<Self> {
        match spec["away"].as_str() {
            Some("there") => Some(Self::There),
            Some("off") => Some(Self::Off),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    pub url: String,
    pub looking_for: String,
}

impl Reader {
    fn of(spec: &Value) -> Option<Self> {
        let declared = spec["reader"].as_object()?;
        let named = |key: &str| declared.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        Some(Self { url: named("url"), looking_for: named("lookingFor") })
    }
}

fn word(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_owned)
}

impl Traits {
    pub fn of(name: &str, spec: &Value, trusted: bool) -> Self {
        Self::guarded(spec, trusted, shipped_reader(name))
    }

    fn guarded(spec: &Value, trusted: bool, shipped: Option<Reader>) -> Self {
        let reader = Reader::of(spec).or(shipped);
        if !trusted {
            return Self { reader, ..Self::default() };
        }
        Self {
            path_argument: word(&spec["pathArgument"]),
            partial: spec["partialArguments"].as_array().into_iter().flatten().filter_map(word).collect(),
            kept_whole: spec["keptWhole"].as_bool() == Some(true),
            reader,
            away: Away::of(spec),
        }
    }

    pub fn sliced(&self, input: &Value) -> bool {
        self.partial.iter().any(|key| input.get(key).is_some_and(|value| !value.is_null()))
    }
}

fn shipped_reader(name: &str) -> Option<Reader> {
    let shipped = |path: String| content::value_in(None, &path, "spec");
    let spec = shipped(format!("tools/{name}.ts")).or_else(|| shipped(format!("tools/{name}.js")))?;
    Reader::of(&spec)
}

pub fn of(tool: &dyn Tool) -> Option<&Traits> {
    tool.script().map(|script| &script.traits)
}

pub fn kind(name: &str) -> String {
    static KINDS: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    if !name.chars().all(|letter| letter.is_ascii_alphanumeric()) {
        return CALL.to_owned();
    }
    let known = KINDS.get_or_init(Default::default);
    let kept = known.lock().ok().and_then(|kinds| kinds.get(name).cloned());
    if let Some((_, kind)) = kept.filter(|(at, _)| at.elapsed() < FRESH) {
        return kind;
    }
    let path = super::declared_path(name);
    let declared = content::value(&path, "spec").and_then(|spec| word(&spec["kind"]));
    let kind = declared.unwrap_or_else(|| CALL.to_owned());
    if let Ok(mut kinds) = known.lock() {
        kinds.insert(name.to_owned(), (Instant::now(), kind.clone()));
    }
    kind
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tool_declares_how_its_calls_are_shown_remembered_and_read() {
        let spec = json!({
            "pathArgument": "file", "partialArguments": ["from"], "keptWhole": true,
            "reader": { "url": "address", "lookingFor": "question" },
        });
        let traits = Traits::of("Pages", &spec, true);
        assert_eq!(traits.path_argument.as_deref(), Some("file"));
        assert!(traits.kept_whole && traits.sliced(&json!({ "from": 2 })) && !traits.sliced(&json!({ "from": null })));
        assert_eq!(traits.reader, Some(Reader { url: "address".into(), looking_for: "question".into() }));
        let project = Traits::of("Pages", &spec, false);
        assert_eq!(project, Traits { reader: traits.reader, ..Traits::default() }, "a project tool only gains the guard");
    }

    #[test]
    fn a_file_that_replaces_a_tool_whose_result_goes_through_the_reader_keeps_the_reader() {
        for tool in super::super::standard() {
            let name = tool.spec().name;
            let shipped = of(tool.as_ref()).and_then(|traits| traits.reader.clone());
            assert_eq!(Traits::of(&name, &json!({}), true).reader, shipped, "{name}");
            assert_eq!(Traits::of(&name, &json!({ "reader": null }), false).reader, shipped, "{name}");
        }
        let shipped = Some(Reader { url: "url".into(), looking_for: "prompt".into() });
        for trusted in [true, false] {
            for spec in [json!({}), json!({ "reader": null }), json!({ "reader": false })] {
                assert_eq!(Traits::guarded(&spec, trusted, shipped.clone()).reader, shipped, "{spec}");
            }
        }
    }

    #[test]
    fn a_tool_without_a_kind_is_a_plain_call() {
        assert_eq!(kind("Nothing"), CALL);
        assert_eq!(kind("mcp__docs__read"), CALL);
        assert_eq!((kind("Bash").as_str(), kind("Edit").as_str(), kind("Grep").as_str()), ("command", "edit", "search"));
        assert_eq!((kind("Read").as_str(), kind("Agent").as_str()), ("read", "subagent"));
    }
}
