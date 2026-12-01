use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

pub const ENTRY: &str = super::declarations::LIBRARY;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Missing,
    ReadOnly,
    Exists,
    Overtaken,
    Invalid(String),
    Failed(String),
}

#[derive(Debug)]
pub struct Change {
    pub source: Option<String>,
    pub values: Value,
    pub body: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Author {
    pub name: String,
    pub seen: Option<i64>,
}

impl Author {
    fn started(&self, path: &str) -> Author {
        Author { name: self.name.clone(), seen: self.seen.or_else(|| super::revision(path)) }
    }
}

struct Section {
    key: String,
    folder: String,
    exports: Vec<String>,
    shown: Value,
}

struct Item {
    section: usize,
    path: String,
    files: Vec<String>,
}

struct Library {
    sections: Vec<Section>,
    items: Vec<Item>,
    paths: Vec<String>,
}

fn ask(export: &str, data: &Value) -> Result<Value, Failure> {
    ask_of(ENTRY, export, data)
}

fn ask_of(entry: &str, export: &str, data: &Value) -> Result<Value, Failure> {
    if super::source(entry).is_none() {
        return Err(Failure::Missing);
    }
    super::call(entry, export, data).ok_or_else(|| Failure::Failed(format!("{entry} did not answer {export}")))
}

fn or_nothing(answer: Result<Value, Failure>) -> Result<Value, Failure> {
    match answer {
        Err(Failure::Missing) => Ok(json!([])),
        answer => answer,
    }
}

fn words(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(str::to_owned)).collect()
}

fn word(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn sections(language: &str) -> Result<(Vec<Section>, Vec<String>), Failure> {
    let declared = or_nothing(ask("sections", &json!({ "language": language })))?;
    let mut folders = BTreeSet::new();
    let mut found = Vec::new();
    for section in declared.as_array().into_iter().flatten() {
        let folder = word(&section["folder"]);
        if folder.is_empty() || !folder.ends_with('/') {
            continue;
        }
        folders.insert(folder.clone());
        folders.extend(words(&section["needs"]).into_iter().filter(|need| need.ends_with('/')));
        let shown = json!({
            "key": section["key"], "label": section["label"], "hint": section["hint"], "icon": section["icon"],
            "creatable": section["creatable"].as_bool().unwrap_or(false),
            "templates": section["templates"].as_array().cloned().unwrap_or_default(),
        });
        found.push(Section { key: word(&section["key"]), folder, exports: words(&section["exports"]), shown });
    }
    Ok((found, folders.into_iter().collect()))
}

fn library(language: &str) -> Result<Library, Failure> {
    let (sections, folders) = sections(language)?;
    let paths: BTreeSet<String> = folders.iter().flat_map(|folder| super::listed(folder)).collect();
    let paths: Vec<String> = paths.into_iter().collect();
    let listed = or_nothing(ask("listing", &json!({ "paths": paths })))?;
    let mut items = Vec::new();
    for item in listed.as_array().into_iter().flatten() {
        let Some(section) = sections.iter().position(|section| section.key == word(&item["section"])) else { continue };
        let path = word(&item["path"]);
        let inside = |path: &String| path.starts_with(&sections[section].folder);
        if inside(&path) {
            items.push(Item { section, path, files: words(&item["files"]).into_iter().filter(inside).collect() });
        }
    }
    Ok(Library { sections, items, paths })
}

fn scripted(path: &str) -> bool {
    path.ends_with(".ts") || path.ends_with(".js")
}

fn evaluated() -> &'static Mutex<HashMap<u64, Value>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Value>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn exports(section: &Section, path: &str, source: &str) -> Value {
    if !scripted(path) || section.exports.is_empty() {
        return json!({});
    }
    let Ok((entry, modules)) = super::modules_with(super::folder().as_deref(), path, source) else {
        return json!({});
    };
    let mut hasher = DefaultHasher::new();
    (&modules, &entry, &section.exports).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(found) = evaluated().lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return found;
    }
    let found: serde_json::Map<String, Value> = section
        .exports
        .iter()
        .map(|name| (name.clone(), script::exported_in(&modules, &entry, name).unwrap_or(Value::Null)))
        .collect();
    let found = Value::Object(found);
    if let Ok(mut cache) = evaluated().lock() {
        cache.insert(key, found.clone());
    }
    found
}

fn asked(section: &Section, path: &str, source: &str, paths: &[String], language: &str) -> Value {
    json!({
        "section": section.key, "path": path, "source": source, "exports": exports(section, path, source),
        "paths": paths, "language": language,
    })
}

fn card(library: &Library, item: &Item, language: &str) -> Value {
    let section = &library.sections[item.section];
    let source = super::editable(&item.path).unwrap_or_default();
    let card = ask("card", &asked(section, &item.path, &source, &[], language)).unwrap_or_default();
    json!({
        "path": item.path, "title": card["title"], "description": card["description"], "avatar": card["avatar"],
        "origin": super::origin(&item.path).name(), "files": item.files,
    })
}

pub fn listing(language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    let sections: Vec<Value> = library
        .sections
        .iter()
        .enumerate()
        .map(|(at, section)| {
            let items: Vec<Value> = library
                .items
                .iter()
                .filter(|item| item.section == at)
                .map(|item| card(&library, item, language))
                .collect();
            let mut shown = section.shown.clone();
            shown["items"] = Value::Array(items);
            shown
        })
        .collect();
    Ok(json!({ "editable": super::editing_root().is_some(), "sections": sections }))
}

fn owner<'a>(library: &'a Library, path: &str) -> Result<&'a Item, Failure> {
    library
        .items
        .iter()
        .find(|item| item.path == path || item.files.iter().any(|file| file == path))
        .ok_or(Failure::Missing)
}

fn beside(path: &str, source: &str) -> Vec<(String, String)> {
    if !scripted(path) {
        return Vec::new();
    }
    let Ok((entry, modules)) = super::modules_with(super::folder().as_deref(), path, source) else {
        return Vec::new();
    };
    modules.into_iter().filter(|(name, _)| *name != entry && !name.starts_with("sdk/") && !name.starts_with(super::declarations::STEPS)).collect()
}

fn opened(library: &Library, item: &Item, path: &str, language: &str) -> Result<Value, Failure> {
    let section = &library.sections[item.section];
    let source = super::editable(path).ok_or(Failure::Missing)?;
    let mut opening = asked(section, path, &source, &library.paths, language);
    opening["modules"] = json!(beside(path, &source));
    let shape = ask("open", &opening)?;
    let card = card(library, item, language);
    Ok(json!({
        "path": path, "item": item.path, "section": section.key, "title": card["title"], "avatar": card["avatar"],
        "origin": super::origin(path).name(), "source": source, "files": item.files,
        "mode": shape["mode"], "language": shape["language"], "fields": shape["fields"], "body": shape["body"],
        "assist": shape["assist"], "outline": shape["outline"], "triggers": shape["triggers"], "actions": shape["actions"],
        "editable": super::editing_root().is_some(), "revision": super::revision(path),
    }))
}

pub fn open(path: &str, language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    opened(&library, owner(&library, path)?, path, language)
}

fn checked(section: &Section, main: bool, path: &str, source: &str) -> Result<(), Failure> {
    if !scripted(path) {
        return Ok(());
    }
    let (entry, modules) = super::modules_with(super::folder().as_deref(), path, source).map_err(Failure::Invalid)?;
    if !main {
        return Ok(());
    }
    for name in &section.exports {
        match script::exported_in(&modules, &entry, name) {
            Ok(Value::Null) => return Err(Failure::Invalid(format!("{path} must export {name}"))),
            Ok(_) => {}
            Err(error) => return Err(Failure::Invalid(error)),
        }
    }
    Ok(())
}

fn changed(edits: &[super::Edit], by: &Author) -> Result<(), Failure> {
    if super::editing_root().is_none() {
        return Err(Failure::ReadOnly);
    }
    super::change(edits, &by.name).map_err(|refused| match refused {
        super::Refused::Overtaken => Failure::Overtaken,
        super::Refused::Failed(why) => Failure::Failed(why),
    })
}

fn added(path: &str, source: &str, by: &Author) -> Result<(), Failure> {
    changed(&[super::Edit::of(path, Some(source)).seen(super::revision(path))], by)
}

pub fn save(path: &str, change: &Change, by: &Author, language: &str) -> Result<Value, Failure> {
    let by = by.started(path);
    let library = library(language)?;
    let item = owner(&library, path)?;
    let section = &library.sections[item.section];
    let current = super::editable(path).ok_or(Failure::Missing)?;
    let (source, moved) = match &change.source {
        Some(source) => (source.clone(), String::new()),
        None => {
            let mut saved = asked(section, path, &current, &library.paths, language);
            saved["values"] = change.values.clone();
            saved["body"] = json!(change.body);
            let answer = ask("save", &saved)?;
            if let Some(error) = answer["error"].as_str() {
                return Err(Failure::Invalid(error.to_owned()));
            }
            (word(&answer["source"]), word(&answer["path"]))
        }
    };
    kept((&library, item, &by), (path, &moved), (&current, &source), language)
}

fn kept(
    (library, item, by): (&Library, &Item, &Author),
    (path, moved): (&str, &str),
    (current, source): (&str, &str),
    language: &str,
) -> Result<Value, Failure> {
    let section = &library.sections[item.section];
    if !moved.is_empty() && moved != path {
        return moved_to((section, by), (path, moved), source, language);
    }
    checked(section, item.path == path, path, source)?;
    if source != current {
        changed(&[super::Edit::of(path, Some(source)).seen(by.seen)], by)?;
    }
    opened(library, item, path, language)
}

pub fn act(path: &str, action: &str, by: &Author, language: &str) -> Result<Value, Failure> {
    let by = by.started(path);
    let library = library(language)?;
    let item = owner(&library, path)?;
    let current = super::editable(path).ok_or(Failure::Missing)?;
    let mut acting = asked(&library.sections[item.section], path, &current, &library.paths, language);
    acting["action"] = json!(action);
    let answer = ask("act", &acting)?;
    if let Some(error) = answer["error"].as_str() {
        return Err(Failure::Invalid(error.to_owned()));
    }
    let source = answer["source"].as_str().unwrap_or(&current).to_owned();
    kept((&library, item, &by), (path, &word(&answer["path"])), (&current, &source), language)
}

fn moved_to(
    (section, by): (&Section, &Author),
    (from, to): (&str, &str),
    source: &str,
    language: &str,
) -> Result<Value, Failure> {
    if !to.starts_with(section.folder.as_str()) || super::override_path(std::path::Path::new(""), to).is_none() {
        return Err(Failure::Invalid(to.to_owned()));
    }
    if super::editable(to).is_some() {
        return Err(Failure::Exists);
    }
    checked(section, true, to, source)?;
    let there = super::Edit::of(to, Some(source)).seen(super::revision(to));
    changed(&[there, super::Edit::of(from, None).seen(by.seen)], by)?;
    open(to, language)
}

#[derive(Debug)]
pub struct Talk {
    pub values: Value,
    pub body: Option<String>,
    pub source: Option<String>,
    pub messages: Value,
    pub context: Value,
}

fn talking(path: &str, talk: &Talk, language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    let item = owner(&library, path)?;
    let section = &library.sections[item.section];
    let current = super::editable(path).ok_or(Failure::Missing)?;
    let mut asking = asked(section, path, &current, &library.paths, language);
    asking["values"] = talk.values.clone();
    asking["body"] = json!(talk.body);
    asking["draft"] = json!(talk.source);
    asking["messages"] = talk.messages.clone();
    asking["context"] = talk.context.clone();
    Ok(asking)
}

pub fn assist(path: &str, talk: &Talk, language: &str) -> Result<String, Failure> {
    Ok(word(&ask("assist", &talking(path, talk, language)?)?["prompt"]))
}

pub fn outline(path: &str, source: &str, language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    let section = &library.sections[owner(&library, path)?.section];
    ask("outline", &json!({ "section": section.key, "path": path, "source": source, "modules": beside(path, source) }))
}

pub fn hints(path: &str, source: &str, facts: &Value, language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    let section = &library.sections[owner(&library, path)?.section];
    let folder = super::folder();
    let mut modules: BTreeMap<String, String> = BTreeMap::new();
    for entry in words(&ask("roots", &json!({ "section": section.key }))?["entries"]) {
        let Ok((named, found)) = super::modules_at(folder.as_deref(), &entry) else { continue };
        let written = |(name, compiled): (String, String)| {
            let text = super::source(&name).unwrap_or(compiled);
            (name, text)
        };
        modules.extend(found.into_iter().map(written));
        let root = modules.get(&named).cloned();
        modules.extend(root.map(|text| (entry, text)));
    }
    let mut asked = facts.clone();
    asked["section"] = json!(section.key);
    asked["source"] = json!(source);
    asked["paths"] = json!(library.paths);
    asked["language"] = json!(language);
    asked["modules"] = json!(modules.into_iter().collect::<Vec<_>>());
    Ok(ask("hints", &asked)?["calls"].clone())
}

pub fn saying(answer: &str) -> String {
    ask("saying", &json!({ "answer": answer })).map(|said| word(&said["reply"])).unwrap_or_default()
}

pub fn assisted(path: &str, talk: &Talk, answer: &str, language: &str) -> Result<Value, Failure> {
    let mut asking = talking(path, talk, language)?;
    asking["answer"] = json!(answer);
    ask("assisted", &asking)
}

pub fn create(
    section: &str,
    name: &str,
    template: Option<&str>,
    by: &Author,
    language: &str,
) -> Result<Value, Failure> {
    let before = library(language)?;
    let folder = &before.sections.iter().find(|found| found.key == section).ok_or(Failure::Missing)?.folder;
    let asked = json!({ "section": section, "name": name, "template": template, "language": language });
    let made = super::call(ENTRY, "create", &asked).ok_or_else(|| Failure::Invalid(name.to_owned()))?;
    let path = word(&made["path"]);
    if !path.starts_with(folder.as_str()) || super::override_path(std::path::Path::new(""), &path).is_none() {
        return Err(Failure::Invalid(path));
    }
    if super::editable(&path).is_some() {
        return Err(Failure::Exists);
    }
    added(&path, &word(&made["source"]), by)?;
    open(&path, language)
}

pub fn create_file(item: &str, name: &str, by: &Author, language: &str) -> Result<Value, Failure> {
    let library = library(language)?;
    let owner = library.items.iter().find(|found| found.path == item).ok_or(Failure::Missing)?;
    let folder = std::path::Path::new(item).parent().and_then(|parent| parent.to_str()).unwrap_or_default();
    let name = name.trim().trim_matches('/');
    let own_folder = format!("{folder}/") != library.sections[owner.section].folder;
    let plain = !name.is_empty()
        && !name.split('/').any(|part| part.starts_with('.'))
        && super::override_path(std::path::Path::new(""), name).is_some();
    if !own_folder || !plain {
        return Err(Failure::Invalid(name.to_owned()));
    }
    let path = format!("{folder}/{name}");
    if super::editable(&path).is_some() {
        return Err(Failure::Exists);
    }
    added(&path, "", by)?;
    open(&path, language)
}

pub fn restore(path: &str, by: &Author, language: &str) -> Result<(), Failure> {
    let library = library(language)?;
    owner(&library, path)?;
    changed(&[super::Edit::of(path, None).seen(by.seen)], by)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(export: &str, data: Value) -> Value {
        ask(export, &data).expect(export)
    }

    #[test]
    fn without_its_file_the_library_lists_nothing_and_one_that_breaks_still_fails() {
        let gone = ask_of("library/zz-none.ts", "sections", &json!({}));
        assert_eq!(gone, Err(Failure::Missing));
        assert_eq!(or_nothing(gone), Ok(json!([])));
        let broken = ask_of(ENTRY, "create", &json!({ "section": "prompts", "name": "x" }));
        assert!(matches!(or_nothing(broken), Err(Failure::Failed(_))));
    }

    fn agent() -> (String, String) {
        ("agents/drafter.ts".to_owned(), DRAFTER.to_owned())
    }

    const DRAFTER: &str = r##"export const spec = {
  name: "drafter",
  label: "Drafter",
  description: "Writes drafts.",
  tools: ["Read", "Grep", "mcp__*"],
  disallowedTools: ["Edit", "Write"],
  permissionMode: "plan",
  observer: ["observer"],
  avatar: {
    shape: "drop",
    color: "#f59e0b",
  },
};

export default `You are a drafter.`;
"##;

    const OBSERVER: &str = r##"export const spec = { name: "observer", invocation: ["observer"], label: "Observer", description: "Watches." };
export default `You watch.`;
"##;

    const WORKFLOW: &str = "import { workflow } from \"sdk\";\nimport { draft, verify, deliver } from \"workflows/steps/general.js\";\n\nexport default workflow({\n  name: \"drafted\",\n  steps: [\n    draft({ agent: \"drafter\" }),\n    verify({ id: \"checks\", agent: \"verifier\", onFail: \"draft\", retries: 3 }),\n    deliver(),\n  ],\n});\n";

    fn about(section: &str, path: &str, source: &str, exported: &[&str]) -> Value {
        let section = Section {
            key: section.into(),
            folder: String::new(),
            exports: exported.iter().map(|name| (*name).to_owned()).collect(),
            shown: Value::Null,
        };
        asked(&section, path, source, &["tools/Read.ts".into(), "skills/verify/SKILL.md".into()], "en")
    }

    #[test]
    fn every_shipped_item_is_listed_under_its_section_with_a_title() {
        let listed = listing("pt-BR").expect("listing");
        let sections = listed["sections"].as_array().expect("sections");
        let keys: Vec<&str> = sections.iter().filter_map(|section| section["key"].as_str()).collect();
        assert_eq!(keys, ["agents", "skills", "prompts", "workflows", "triggers", "tools", "styles", "scripts"]);
        for section in sections {
            let items = section["items"].as_array().expect("items");
            assert!(
                items.iter().all(|item| item["title"].as_str().is_some_and(|title| !title.is_empty())),
                "{items:?}"
            );
        }
        for item in sections[1]["items"].as_array().expect("skills") {
            let folder = item["path"].as_str().and_then(|path| path.strip_suffix("SKILL.md")).expect("a skill");
            let beside = crate::listed(folder).len() - 1;
            assert_eq!(item["files"].as_array().map_or(0, Vec::len) > 0, beside > 0, "{folder}");
        }
    }

    #[test]
    fn every_shipped_agent_opens_as_a_form_and_saves_back_to_the_same_meaning() {
        for path in crate::paths().into_iter().filter(|path| path.starts_with("agents/")) {
            let source = String::from_utf8(crate::builtin(path).expect("shipped").into_owned()).expect("text");
            let about = about("agents", path, &source, &["spec", "default"]);
            let shape = run("open", about.clone());
            assert_eq!(shape["mode"], "form", "{path}");
            let mut saved = about.clone();
            saved["values"] = json!({});
            saved["body"] = Value::Null;
            let again = word(&run("save", saved)["source"]);
            assert_eq!(script::exported(path, &again, "spec"), script::exported(path, &source, "spec"), "{path}");
            assert_eq!(script::exported(path, &again, "default"), script::exported(path, &source, "default"), "{path}");
        }
    }

    #[test]
    fn a_form_change_reaches_the_agent_s_file_and_keeps_what_the_form_does_not_show() {
        let (path, source) = agent();
        let mut saved = about("agents", &path, &source, &["spec", "default"]);
        saved["values"] = json!({ "label": "Builder", "tools": ["Read"], "avatar.color": "#000000", "model": "" });
        saved["body"] = json!("Use `code` and ${nothing} \\ here.");
        let again = word(&run("save", saved)["source"]);
        let spec = script::exported(&path, &again, "spec").expect("spec");
        assert_eq!(spec["label"], "Builder");
        assert_eq!(spec["tools"], json!(["Read"]));
        assert_eq!(spec["avatar"], json!({ "shape": "drop", "color": "#000000" }));
        assert_eq!(spec["observer"], json!(["observer"]), "untouched");
        assert!(spec.get("model").is_none());
        assert_eq!(script::exported(&path, &again, "default").expect("default"), "Use `code` and ${nothing} \\ here.");
    }

    #[test]
    fn an_agent_is_offered_the_modes_by_name_the_observers_that_say_so_and_keeps_an_old_mode_untouched() {
        let (path, source) = agent();
        let mut about = about("agents", &path, &source, &["spec", "default"]);
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("agents")).expect("dir");
        std::fs::write(folder.path().join("agents/drafter.ts"), DRAFTER).expect("drafter");
        std::fs::write(folder.path().join("agents/observer.ts"), OBSERVER).expect("observer");
        assert_eq!(crate::use_folder(folder.path().to_path_buf()), Ok(()));
        about["paths"] = json!(["agents/drafter.ts", "agents/observer.ts"]);
        let fields = run("open", about.clone())["fields"].clone();
        let field =
            |key: &str| fields.as_array().into_iter().flatten().find(|field| field["key"] == key).cloned().expect(key);
        assert_eq!(field("permissionMode")["value"], "read");
        let modes = field("permissionMode")["options"].clone();
        let modes: Vec<&str> =
            modes.as_array().into_iter().flatten().filter_map(|mode| mode["value"].as_str()).collect();
        assert_eq!(modes, ["auto", "ask", "read"]);
        assert_eq!(field("observer")["options"], json!(["observer"]));
        about["body"] = json!("You are.");
        about["values"] = json!({ "permissionMode": "read", "invocation": [] });
        let kept = word(&run("save", about.clone())["source"]);
        assert!(kept.contains("permissionMode: \"plan\"") && !kept.contains("invocation"), "{kept}");
        about["values"] = json!({ "permissionMode": "ask", "invocation": ["observer"] });
        let changed = word(&run("save", about)["source"]);
        assert!(changed.contains("permissionMode: \"ask\"") && changed.contains("\"observer\""), "{changed}");
    }

    #[test]
    fn the_chat_gets_what_was_attached_and_of_an_item_only_what_this_agent_did() {
        let (path, source) = agent();
        let mut asking = about("agents", &path, &source, &["spec", "default"]);
        asking["messages"] = json!([{ "role": "user", "text": "why?" }]);
        asking["values"] = json!({});
        asking["body"] = Value::Null;
        asking["context"] = json!([
            { "kind": "file", "label": "a.md", "text": "FILE" },
            { "kind": "item", "label": "Pay", "text": "ITEM", "runs": [
                { "agent": "drafter", "step": "draft", "text": "MINE" },
                { "agent": "other", "step": "ship", "text": "THEIRS" },
            ] },
        ]);
        let prompt = word(&run("assist", asking)["prompt"]);
        assert!(
            ["FILE", "ITEM", "MINE"].iter().all(|part| prompt.contains(part)) && !prompt.contains("THEIRS"),
            "{prompt}"
        );
    }

    #[test]
    fn a_skill_keeps_its_other_front_matter_and_takes_a_long_description() {
        let source = "---\nname: mine\ndescription: |-\n  First.\n  Second.\nallowed-tools: Read\n---\n\nBody.\n";
        let about = about("skills", "skills/mine/SKILL.md", source, &[]);
        let shape = run("open", about.clone());
        assert_eq!(shape["fields"][1]["value"], "First.\nSecond.");
        assert_eq!(shape["body"]["text"], "Body.\n");
        let mut saved = about;
        saved["values"] = json!({ "name": "mine", "description": "Use it: always", "disable-model-invocation": true });
        saved["body"] = json!("New body.");
        let again = word(&run("save", saved)["source"]);
        assert_eq!(
            again,
            "---\nname: mine\ndescription: \"Use it: always\"\nallowed-tools: Read\ndisable-model-invocation: true\n---\n\nNew body.\n"
        );
    }

    #[test]
    fn a_plain_prompt_is_a_text_and_one_with_code_stays_code() {
        let plain = run("open", about("prompts", "prompts/a.js", "export default `Say \\`hi\\`.`;\n", &["default"]));
        assert_eq!(plain["mode"], "form");
        assert_eq!(plain["body"]["text"], "Say `hi`.");
        let coded = "const a = 1;\nexport default function () { return `${a}`; }\n";
        assert_eq!(run("open", about("prompts", "prompts/b.js", coded, &["default"]))["mode"], "code");
        let workflow = run("card", about("workflows", "workflows/drafted.ts", WORKFLOW, &[]));
        assert_eq!(workflow["description"], "draft → checks → deliver", "{workflow}");
    }

    #[test]
    fn a_new_item_gets_a_path_from_its_name_and_broken_code_is_refused() {
        let made = run("create", json!({ "section": "agents", "name": "Revisor de Segurança", "language": "pt-BR" }));
        assert_eq!(made["path"], "agents/revisor-de-seguranca.ts");
        let source = word(&made["source"]);
        let section = Section {
            key: "agents".into(),
            folder: "agents/".into(),
            exports: vec!["spec".into(), "default".into()],
            shown: Value::Null,
        };
        assert_eq!(checked(&section, true, "agents/x.ts", &source), Ok(()));
        assert!(matches!(checked(&section, true, "agents/x.ts", "export const spec = {"), Err(Failure::Invalid(_))));
        assert!(matches!(checked(&section, true, "agents/x.ts", "export const spec = {};"), Err(Failure::Invalid(_))));
        assert!(ask("create", &json!({ "section": "prompts", "name": "x" })).is_err());
    }

    #[test]
    fn a_new_workflow_takes_the_steps_of_the_area_chosen() {
        let listed = listing("pt-BR").expect("listing");
        let section = listed["sections"].as_array().expect("sections").iter().find(|found| found["key"] == "workflows");
        let templates: Vec<Value> = section.expect("workflows")["templates"].as_array().cloned().unwrap_or_default();
        let keys: Vec<&str> = templates.iter().filter_map(|template| template["key"].as_str()).collect();
        assert_eq!(keys, ["general"]);
        for (template, wanted, module) in [
            ("general", "draft({", "workflows/steps/draft.js"),
            ("other", "draft({", "workflows/steps/draft.js"),
            ("", "draft({", "workflows/steps/draft.js"),
        ] {
            let asked = if template.is_empty() { Value::Null } else { json!(template) };
            let made = run("create", json!({ "section": "workflows", "name": "Novo", "template": asked }));
            assert_eq!(made["path"], "workflows/novo.ts");
            assert!(word(&made["source"]).contains(wanted), "{template}: {made}");
            assert!(crate::shipped(module).is_some(), "{module} is shipped");
        }
    }

    #[test]
    fn a_new_trigger_is_kept_beside_the_workflows_is_valid_and_is_not_one_of_them() {
        let asked = json!({ "section": "triggers", "name": "Fim do mês", "language": "pt-BR" });
        let made = run("create", asked);
        assert_eq!(made["path"], "workflows/triggers/fim-do-mes.ts");
        let source = word(&made["source"]);
        let section = Section {
            key: "triggers".into(),
            folder: "workflows/triggers/".into(),
            exports: vec!["default".into()],
            shown: Value::Null,
        };
        assert_eq!(checked(&section, true, "workflows/triggers/fim-do-mes.ts", &source), Ok(()), "{source}");
        let card = run("card", about("triggers", "workflows/triggers/fim-do-mes.ts", &source, &["default"]));
        assert_eq!((&card["title"], &card["description"]), (&json!("Fim do mês"), &json!("item.step.finished")));
        let listed = run("listing", json!({ "paths": ["workflows/a.ts", "workflows/steps/b.ts", "workflows/triggers/c.ts"] }));
        let found: Vec<(String, String)> = listed
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| (word(&item["section"]), word(&item["path"])))
            .collect();
        let wanted = [("workflows", "workflows/a.ts"), ("triggers", "workflows/triggers/c.ts")];
        assert_eq!(found, wanted.map(|(section, path)| (section.to_owned(), path.to_owned())));
    }

    #[test]
    fn a_script_of_the_bank_shows_its_spec_and_a_new_one_is_valid() {
        for path in crate::paths().into_iter().filter(|path| path.starts_with("scripts/")) {
            let source = String::from_utf8_lossy(&crate::builtin(path).expect("shipped")).into_owned();
            let card = run("card", about("scripts", path, &source, &["spec"]));
            assert_eq!(card["title"].as_str(), path.strip_prefix("scripts/").and_then(|name| name.strip_suffix(".ts")));
            assert!(card["description"].as_str().is_some_and(|text| !text.is_empty()), "{path}");
            assert_eq!(run("open", about("scripts", path, &source, &["spec"]))["mode"], "code");
        }
        let declared = crate::value("repl/bank.ts", "format").expect("the bank declares its format");
        let (sections, _) = sections("en").expect("sections");
        let shown = sections.iter().find(|section| section.key == "scripts").map(|section| section.folder.as_str());
        assert_eq!(shown, declared["bank"].as_str(), "the section's folder is the bank's");
        let made = run("create", json!({ "section": "scripts", "name": "Contar arquivos", "language": "pt-BR" }));
        assert_eq!(made["path"], "scripts/contar-arquivos.ts");
        let section = Section {
            key: "scripts".into(),
            folder: "scripts/".into(),
            exports: vec!["spec".into()],
            shown: Value::Null,
        };
        assert_eq!(checked(&section, true, "scripts/contar-arquivos.ts", &word(&made["source"])), Ok(()));
    }

    #[test]
    fn a_proposed_script_waits_for_approval_and_the_approve_action_moves_it_into_the_bank() {
        let source =
            "export const spec = { name: \"tidy\", description: \"Tidy.\" };\nexport async function run() {}\n";
        let waiting = about("scripts", "scripts/proposed/tidy.ts", source, &["spec"]);
        assert!(run("card", waiting.clone())["description"].as_str().is_some_and(|text| text.starts_with("Proposed")));
        let shape = run("open", waiting.clone());
        assert_eq!((&shape["mode"], &shape["actions"][0]["key"]), (&json!("code"), &json!("approve")));
        let mut acting = waiting;
        acting["action"] = json!("approve");
        let approved = run("act", acting.clone());
        assert_eq!((&approved["path"], &approved["source"]), (&json!("scripts/tidy.ts"), &json!(source)));
        acting["action"] = json!("delete");
        assert!(run("act", acting)["error"].is_string());
        let banked = about("scripts", "scripts/tidy.ts", source, &["spec"]);
        assert_eq!(run("open", banked.clone())["actions"], json!([]));
        let mut again = banked;
        again["action"] = json!("approve");
        assert!(run("act", again)["error"].is_string());
    }

    #[test]
    fn the_chat_request_carries_the_draft_and_the_reply_changes_only_what_fits() {
        let (path, source) = agent();
        let mut asking = about("agents", &path, &source, &["spec", "default"]);
        asking["values"] = json!({ "label": "Builder" });
        asking["body"] = json!("First line.\nSecond line.");
        asking["draft"] = Value::Null;
        asking["messages"] = json!([{ "role": "user", "text": "encurte" }]);
        let prompt = word(&run("assist", asking.clone())["prompt"]);
        assert!(prompt.contains("\"value\": \"Builder\""), "{prompt}");
        assert!(prompt.contains("First line.\nSecond line.") && prompt.contains("<person>\nencurte\n</person>"));
        asking["answer"] = json!(
            "```json\n{\"reply\": \"Feito.\", \"values\": {\"tools\": [\"Read\"], \"permissionMode\": \"nope\", \"x\": 1}, \"edits\": [{\"find\": \"Second\", \"replace\": \"Last\"}, {\"find\": \"absent\", \"replace\": \"\"}], \"text\": null}\n```"
        );
        let done = run("assisted", asking.clone());
        assert_eq!(done["values"], json!({ "tools": ["Read"] }));
        assert_eq!(done["body"], "First line.\nLast line.");
        assert_eq!(done["source"], Value::Null);
        assert!(done["reply"].as_str().is_some_and(|reply| reply.starts_with("Feito. (1 ")), "{done}");
        asking["answer"] = json!("Só uma resposta.");
        let talked = run("assisted", asking);
        assert_eq!(talked["reply"], "Só uma resposta.");
        assert_eq!(talked["body"], Value::Null);
        assert_eq!(talked["values"], json!({}));
    }

    #[test]
    fn a_code_item_takes_the_whole_new_text_as_its_source() {
        let mut asking = about("workflows", "workflows/drafted.ts", WORKFLOW, &[]);
        asking["values"] = json!({});
        asking["body"] = Value::Null;
        asking["draft"] = json!("draft");
        asking["messages"] = json!([]);
        assert!(
            word(&run("assist", asking.clone())["prompt"])
                .contains("<text name=\"workflows/drafted.ts\" language=\"typescript\">\ndraft\n</text>")
        );
        asking["answer"] = json!("{\"reply\": \"ok\", \"text\": \"new\"}");
        let done = run("assisted", asking);
        assert_eq!((&done["source"], &done["body"]), (&json!("new"), &Value::Null));
    }

    #[test]
    fn the_reply_is_read_out_of_an_answer_still_being_written() {
        assert_eq!(saying("{\"rep"), "");
        assert_eq!(saying("```json\n{\"reply\": \"Fiz a mu"), "Fiz a mu");
        assert_eq!(saying("{\"reply\": \"linha\\nnova \\\"x\\\" \\u00e"), "linha\nnova \"x\" ");
        assert_eq!(saying("{\"reply\": \"pronto\", \"values\": {"), "pronto");
        assert_eq!(saying("Sem formato."), "Sem formato.");
    }

    #[test]
    fn a_skill_field_follows_the_size_and_shape_the_skills_format_asks_for() {
        let source = "---\nname: other\ndescription: Short.\nmetadata:\n  author: me\n---\n\nBody.\n";
        let about = about("skills", "skills/mine/SKILL.md", source, &[]);
        let shape = run("open", about.clone());
        assert_eq!(shape["mode"], "form", "a nested block does not push the skill to code");
        assert_eq!((&shape["fields"][0]["max"], &shape["fields"][1]["max"]), (&json!(64), &json!(1024)));
        assert_eq!(shape["fields"][0]["readOnly"], false);
        assert_eq!(shape["body"]["maxLines"], 500);
        let saving = |values: Value| {
            let mut saved = about.clone();
            saved["values"] = values;
            saved["body"] = Value::Null;
            run("save", saved)
        };
        assert!(
            saving(json!({ "description": "x".repeat(1025) }))["error"].as_str().is_some_and(|e| e.contains("1024"))
        );
        assert!(saving(json!({ "description": " " }))["error"].is_string());
        assert!(saving(json!({ "name": "Not--valid" }))["error"].is_string());
        assert!(saving(json!({ "compatibility": "y".repeat(501) }))["error"].is_string());
        let kept =
            word(&saving(json!({ "name": "other", "description": "x".repeat(1024), "license": "MIT" }))["source"]);
        assert!(kept.contains("metadata:\n  author: me\n") && kept.contains("license: MIT\n"), "{kept}");
    }

    const STYLE: &str = "---\nname: Brief\ndescription: Says less.\nkeep-coding-instructions: true\n---\n\nSay less.\n";

    #[test]
    fn a_trigger_imported_from_a_file_is_one_of_the_workflow_s() {
        let folder = tempfile::tempdir().expect("folder");
        let triggers = folder.path().join("workflows/triggers");
        std::fs::create_dir_all(&triggers).expect("triggers");
        let urgent = "import { on } from \"sdk\";\n\nexport default on(\"desk.made\", {}, { name: \"Urgent\" });\n";
        std::fs::write(triggers.join("urgent.ts"), urgent).expect("trigger");
        let source = "import { workflow, on } from \"sdk\";\nimport urgent from \"./triggers/urgent.ts\";\nexport default workflow({ name: \"w\", triggers: [on(\"a.b\"), urgent], steps: [] });\n";
        std::fs::write(folder.path().join("workflows/w.ts"), source).expect("workflow");
        assert!(crate::use_folder(folder.path().to_path_buf()).is_ok());
        let wanted = json!(["a.b", "desk.made"]);
        assert_eq!(names(&outline("workflows/w.ts", source, "en").expect("outline")["triggers"]), wanted);
        assert_eq!(names(&open("workflows/w.ts", "en").expect("open")["triggers"]), wanted);
    }

    fn names(triggers: &serde_json::Value) -> serde_json::Value {
        triggers.as_array().into_iter().flatten().map(|trigger| trigger["name"].clone()).collect()
    }

    #[test]
    fn a_workflow_gives_its_steps_with_the_agent() {
        let shipped = |path: &str| String::from_utf8_lossy(&crate::builtin(path).expect("shipped")).into_owned();
        let source = WORKFLOW;
        let steps = run("outline", json!({ "section": "workflows", "path": "workflows/w.ts", "source": source }))["steps"].clone();
        assert_eq!((&steps[0]["name"], &steps[0]["agent"]), (&json!("draft"), &json!("drafter")));
        assert!(
            steps[0]["line"]
                .as_u64()
                .is_some_and(|line| source.lines().nth(line as usize - 1).is_some_and(|text| text.contains("draft(")))
        );
        let checks = steps.as_array().expect("steps").iter().find(|step| step["name"] == "checks").expect("checks");
        assert_eq!((&checks["agent"], &checks["notes"]), (&json!("verifier"), &json!([])));
        assert_eq!(run("outline", json!({ "section": "agents", "path": "agents/a.ts", "source": source }))["steps"], json!([]));
        let triggers = |source: &str| run("outline", json!({ "section": "workflows", "path": "workflows/w.ts", "source": source }))["triggers"].clone();
        let triggers = |source: &str| names(&triggers(source));
        assert_eq!(triggers("workflow({ triggers: [], steps: [on(\"late\")] })"), json!([]));
        assert_eq!(triggers("workflow({ steps: [] })"), json!([]));
        let declared = "workflow({\n  triggers: [on(\"a.b\", { x: [1, 2] }), // on(\"no.one\")\n    on('c.d', { note: \"on('z')\" }), on(\"a.b\")],\n  steps: [on(\"late\")],\n})";
        assert_eq!(triggers(declared), json!(["a.b", "c.d"]));
        let computed = "workflow({ triggers: kinds.map((kind) => on(\"item.done\", kind, { title: f(1) })), accepts: [] })";
        assert_eq!(triggers(computed), json!(["item.done"]));
        let modules = json!([["workflows/triggers/urgent.ts", "// on(\"no.one\")\nexport default on(\"desk.made\", {}, { name: \"on('z')\" });"]]);
        let sourced = |source: &str| names(&run("outline", json!({ "section": "workflows", "path": "workflows/w.ts", "source": source, "modules": modules }))["triggers"]);
        let importing = "import urgent from \"./triggers/urgent.ts\";\nexport default workflow({ triggers: [on(\"a.b\"), urgent], steps: [] });";
        assert_eq!(sourced(importing), json!(["a.b", "desk.made"]));
        assert_eq!(sourced("import urgent from \"./triggers/urgent\";\nworkflow({ triggers: [], steps: [urgent] })"), json!([]));
        assert_eq!(sourced("import other from \"./triggers/gone.ts\";\nworkflow({ triggers: [other] })"), json!([]));
        let nested = "workflow({ triggers: [on(\"a.b\", on(\"c.d\")), on(\"e.f\")] })";
        assert_eq!(triggers(nested), json!(["a.b", "c.d", "e.f"]));
        let timers = json!([["workflows/triggers/night.ts", "export default on(\"schedule\", { cron: \"0 22 * * *\", title: \"Night\" });"]]);
        let schedules = |source: &str| run("outline", json!({ "section": "workflows", "path": "workflows/w.ts", "source": source, "modules": timers }))["triggers"].clone();
        let timed = "workflow({ triggers: [on(\"a.b\"), on('schedule', {\n  input: { title: \"inner\" }, // title: \"no\"\n  cron: \"0 9 * * *\", zone: 'UTC' }),\n  on(\"schedule\", { cron: \"0 8 * * 1\", title: \"The \\\"week\\\"\", businessDays: true, until: \"2026-12-31\" }), on(\"schedule\", made), on(\"schedule\", { cron: \"0 9 * * *\", zone: \"UTC\" })] })";
        assert_eq!(
            schedules(timed),
            json!([
                { "name": "a.b", "line": 1 },
                { "name": "schedule", "line": 1, "cron": "0 9 * * *", "zone": "UTC" },
                { "name": "schedule", "line": 4, "title": "The \"week\"", "cron": "0 8 * * 1", "until": "2026-12-31", "businessDays": true },
                { "name": "schedule", "line": 4 },
            ])
        );
        assert_eq!(run("outline", json!({ "section": "agents", "path": "agents/a.ts", "source": timed }))["triggers"], json!([]));
        let importing = "import night from \"./triggers/night.ts\";\nworkflow({ triggers: [night, on(\"schedule\", { cron: \"0 7 * * *\" })] })";
        assert_eq!(
            schedules(importing),
            json!([
                { "name": "schedule", "line": null, "title": "Night", "cron": "0 22 * * *" },
                { "name": "schedule", "line": 2, "cron": "0 7 * * *" },
            ])
        );
        let style = run("open", about("styles", "output-styles/brief.md", STYLE, &[]));
        assert_eq!((&style["mode"], &style["fields"][3]["value"]), (&json!("form"), &json!(true)));
        let tool = run("card", about("tools", "tools/Read.ts", &shipped("tools/Read.ts"), &["spec"]));
        assert_eq!(tool["title"], "Read");
    }
}
