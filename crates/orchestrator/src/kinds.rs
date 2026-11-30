use std::path::Path;

use domain::Language;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const FILE: &str = content::declarations::REPOSITORY_KINDS;
const EXPORT: &str = "kinds";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryKind {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub describe: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub workspace: String,
}

pub const IN_PLACE: &str = "folder";

pub fn in_place(kind: &str) -> bool {
    !kind.is_empty() && listed(Language::English).iter().any(|known| known.key == kind && known.workspace == IN_PLACE)
}

fn declared(found: Value) -> Vec<RepositoryKind> {
    let listed = found.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut kept: Vec<RepositoryKind> = Vec::new();
    for entry in listed {
        let Ok(mut kind) = serde_json::from_value::<RepositoryKind>(entry.clone()) else { continue };
        kind.key = kind.key.trim().to_owned();
        if kind.key.is_empty() || kept.iter().any(|known| known.key == kind.key) {
            continue;
        }
        if kind.label.trim().is_empty() {
            kind.label = kind.key.clone();
        }
        kept.push(kind);
    }
    kept
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RepositoryField {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub brief: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub describe: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub within: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub suggests: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub row: Value,
}

pub const LINES: &str = "lines";
pub const TEXT: &str = "text";
pub const SUBFOLDER: &str = "subfolder";
pub const REMOTE: &str = "remote";
const TYPES: [&str; 4] = [LINES, TEXT, SUBFOLDER, REMOTE];
const FIELDS: &str = "fields";
const CLOSING: &str = "closing";
const NAMED: &str = "named";

fn declared_fields(found: Value) -> Vec<RepositoryField> {
    let listed = found.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut kept: Vec<RepositoryField> = Vec::new();
    for entry in listed {
        let Ok(mut field) = serde_json::from_value::<RepositoryField>(entry.clone()) else { continue };
        field.key = field.key.trim().to_owned();
        let known = TYPES.contains(&field.kind.as_str());
        if field.key.is_empty() || !known || kept.iter().any(|had| had.key == field.key) {
            continue;
        }
        if field.label.trim().is_empty() {
            field.label = field.key.clone();
        }
        kept.push(field);
    }
    kept
}

pub fn fields_in(root: Option<&Path>, language: Language) -> Vec<RepositoryField> {
    let asked = json!({ "language": language.code() });
    declared_fields(content::call_in(root, FILE, FIELDS, &asked).unwrap_or_default())
}

pub fn fields(language: Language) -> Vec<RepositoryField> {
    fields_in(content::folder().as_deref(), language)
}

pub fn named() -> String {
    let found = content::value_in(content::folder().as_deref(), FILE, NAMED).unwrap_or_default();
    found.as_str().map(str::trim).unwrap_or_default().to_owned()
}

pub fn closing() -> String {
    let found = content::value_in(content::folder().as_deref(), FILE, CLOSING).unwrap_or_default();
    found.as_str().map(str::trim).unwrap_or_default().to_owned()
}

fn trimmed_lines(value: &Value) -> Vec<String> {
    match value {
        Value::String(line) => Some(line.trim()).filter(|line| !line.is_empty()).map(str::to_owned).into_iter().collect(),
        Value::Array(listed) => listed.iter().filter_map(Value::as_str).map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

fn subfolder(value: &Value, label: &str) -> Result<Option<Value>, String> {
    let folder = value.as_str().unwrap_or_default().trim().trim_matches('/').to_owned();
    if folder.is_empty() {
        return Ok(None);
    }
    let normal = Path::new(&folder).components().all(|part| matches!(part, std::path::Component::Normal(_)));
    if normal { Ok(Some(Value::String(folder))) } else { Err(format!("{label}: {folder} must be a folder inside the repository.")) }
}

pub fn normalized(fields: &[RepositoryField], name: &str, value: &Value) -> Result<Option<Value>, String> {
    let declared = fields.iter().find(|field| field.key == name);
    match (declared.map(|field| field.kind.as_str()), value) {
        (_, Value::Null) => Ok(None),
        (Some(LINES), _) => Ok(Some(Value::from(trimmed_lines(value))).filter(|kept| kept.as_array().is_some_and(|lines| !lines.is_empty()))),
        (Some(SUBFOLDER), _) => subfolder(value, declared.map_or(name, |field| field.label.as_str())),
        (_, Value::String(text)) => Ok(Some(text.trim()).filter(|text| !text.is_empty()).map(|text| Value::String(text.to_owned()))),
        (_, Value::Array(listed)) if listed.iter().all(Value::is_string) => Ok(Some(Value::from(trimmed_lines(value)))),
        (_, other) => Ok(Some(other.clone())),
    }
}

pub fn listed_in(root: Option<&Path>, language: Language) -> Vec<RepositoryKind> {
    let asked = json!({ "language": language.code() });
    declared(content::call_in(root, FILE, EXPORT, &asked).unwrap_or_default())
}

pub fn listed(language: Language) -> Vec<RepositoryKind> {
    listed_in(content::folder().as_deref(), language)
}

#[cfg(test)]
pub(crate) fn declared_for_tests() {
    let Ok(folder) = tempfile::tempdir().map(tempfile::TempDir::keep) else { return };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/repositories").join(FILE);
    let file = folder.join(FILE);
    let made = file.parent().is_some_and(|parent| std::fs::create_dir_all(parent).is_ok());
    if made && std::fs::copy(fixture, file).is_ok() {
        let _ = content::use_folder(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(folder: &Path, source: &str) {
        let file = folder.join(FILE);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, source).expect("file");
    }

    fn keys(kinds: &[RepositoryKind]) -> Vec<&str> {
        kinds.iter().map(|kind| kind.key.as_str()).collect()
    }

    #[test]
    fn the_platform_only_declares_a_folder_the_agent_works_in_directly() {
        let english = listed_in(None, Language::English);
        assert_eq!(keys(&english), ["folder"]);
        assert_eq!(english[0].label, "Folder");
        assert_eq!(english[0].workspace, IN_PLACE);
        assert_eq!(listed_in(None, Language::Portuguese)[0].label, "Pasta");
        assert!(fields_in(None, Language::English).is_empty(), "the fields come from the content a package brings");
    }

    #[test]
    fn the_kinds_of_the_user_replace_the_built_in_ones() {
        let folder = tempfile::tempdir().expect("folder");
        let source = r#"export function kinds({ language }) {
            return [{ key: " mobile ", label: language === "en" ? "Mobile app" : "App móvel" }, { key: "docs" }, { key: "docs", label: "Again" }, { label: "No key" }, { key: "" }];
        }"#;
        placed(folder.path(), source);
        let found = listed_in(Some(folder.path()), Language::English);
        let mobile = RepositoryKind { key: "mobile".into(), label: "Mobile app".into(), describe: String::new(), workspace: String::new() };
        let docs = RepositoryKind { key: "docs".into(), label: "docs".into(), describe: String::new(), workspace: String::new() };
        assert_eq!(found, [mobile, docs]);
        assert_eq!(serde_json::to_value(&found[0]).expect("json"), json!({ "key": "mobile", "label": "Mobile app" }));
    }

    #[test]
    fn a_package_declares_the_fields_of_a_place_and_what_cannot_be_read_is_skipped() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/repositories");
        let found = fields_in(Some(&fixture), Language::Portuguese);
        let keys: Vec<&str> = found.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["remote", "run", "verify", "suite", "suiteFolder"]);
        assert_eq!(found[1].label, "Rodar");
        assert_eq!(found[1].brief, "To run");
        assert_eq!(found[4].kind, SUBFOLDER);
        let odd = json!([{ "key": "a", "type": "nada" }, { "key": "b", "type": "text" }, { "key": "b", "type": "lines" }, { "type": "text" }]);
        assert_eq!(declared_fields(odd).iter().map(|field| field.key.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn the_tool_offers_the_declared_kinds_and_only_the_declared_fields() {
        let spec = content::value_in(None, "tools/conditional/AddRepository.ts", "spec").unwrap_or_default();
        let properties = &spec["input"]["properties"];
        assert_eq!(properties["kind"]["enum"], json!(["folder"]));
        assert!(properties["run"].is_null(), "with no package the platform asks for no development field");
        assert!(properties["directory"].is_object());
        assert_eq!(closing(), "");
    }

    #[test]
    fn each_field_is_cleaned_by_the_type_it_declares() {
        let fields = fields_in(Some(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/repositories")), Language::English);
        let clean = |name: &str, value: Value| normalized(&fields, name, &value);
        assert_eq!(clean("run", json!(" bun dev ")), Ok(Some(json!(["bun dev"]))));
        assert_eq!(clean("verify", json!(["bun test", " ", " lint "])), Ok(Some(json!(["bun test", "lint"]))));
        assert_eq!(clean("verify", json!([])), Ok(None));
        assert_eq!(clean("suiteFolder", json!("/suite/")), Ok(Some(json!("suite"))));
        assert!(clean("suiteFolder", json!("../fora")).is_err());
        assert_eq!(clean("remote", json!(" https://x/y ")), Ok(Some(json!("https://x/y"))));
        assert_eq!(clean("mine", json!(" valor ")), Ok(Some(json!("valor"))));
        assert_eq!(clean("mine", json!({ "a": 1 })), Ok(Some(json!({ "a": 1 }))));
        assert_eq!(clean("mine", Value::Null), Ok(None));
    }

    #[test]
    fn a_kind_can_declare_that_the_agent_works_in_the_folder_itself() {
        let folder = tempfile::tempdir().expect("folder");
        let source = r#"export function kinds() { return [{ key: "notes", label: "Notas", workspace: "folder" }, { key: "app" }]; }"#;
        placed(folder.path(), source);
        let found = listed_in(Some(folder.path()), Language::English);
        assert_eq!(found[0].workspace, IN_PLACE);
        assert!(found[1].workspace.is_empty(), "with nothing declared the repository keeps its own git worktree");
        assert!(!in_place("application"), "the shipped kinds keep a worktree");
        assert!(!in_place(""));
    }

    #[test]
    fn a_declaration_that_is_not_a_list_leaves_no_kinds() {
        assert!(declared(json!({ "key": "x" })).is_empty());
        assert!(declared(Value::Null).is_empty());
    }
}
