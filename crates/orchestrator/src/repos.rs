use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::git;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub id: String,
    pub name: String,
    pub directory: Option<PathBuf>,
    pub kind: String,
    pub fields: Value,
    pub read_only: bool,
    pub in_place: bool,
}

impl Checkout {
    pub fn scratch(directory: &Path) -> Checkout {
        Checkout {
            id: String::new(),
            name: String::new(),
            directory: Some(directory.to_path_buf()),
            kind: String::new(),
            fields: Value::Null,
            read_only: false,
            in_place: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub checkout: Checkout,
    pub path: PathBuf,
    pub branch: String,
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().map(str::trim).unwrap_or_default().to_owned()
}

fn commands(value: &Value, name: &str) -> Vec<String> {
    if let Some(line) = value[name].as_str() {
        return Some(line.trim()).filter(|line| !line.is_empty()).map(str::to_owned).into_iter().collect();
    }
    let listed = value[name].as_array().map(Vec::as_slice).unwrap_or_default();
    listed.iter().filter_map(Value::as_str).map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

fn quoted(commands: &[String]) -> String {
    commands.iter().map(|command| format!("`{command}`")).collect::<Vec<_>>().join(", ")
}

const PERSON_LETTERS: usize = 16;

const OWN: [&str; 5] = ["id", "directory", "kind", "bindings", "readOnly"];

fn own_fields(repository: &Value) -> Value {
    let listed = repository.as_object().into_iter().flatten().filter(|(name, _)| !OWN.contains(&name.as_str()));
    Value::Object(listed.map(|(name, value)| (name.clone(), value.clone())).collect())
}

impl Checkout {
    pub fn lines(&self, field: &str) -> Vec<String> {
        commands(&self.fields, field)
    }

    pub fn text(&self, field: &str) -> String {
        text(&self.fields, field)
    }
}

fn checkout(repository: &Value) -> Checkout {
    let directory = Some(text(repository, "directory")).filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let capability = crate::kinds::named();
    let named = if capability.is_empty() { String::new() } else { text(&repository["bindings"][&capability], "value") };
    let folder = directory.as_deref().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned());
    let name = if named.is_empty() { folder.unwrap_or_default() } else { named };
    Checkout {
        id: store::settled_id(&text(repository, "id")),
        name,
        directory,
        kind: text(repository, "kind"),
        in_place: crate::kinds::in_place(&text(repository, "kind")),
        fields: own_fields(repository),
        read_only: repository["readOnly"].as_bool() == Some(true),
    }
}

pub fn of_input(input: &Value, fallback: Option<&Path>) -> Vec<Checkout> {
    let listed = input["application"]["repositories"].as_array().map(Vec::as_slice).unwrap_or_default();
    let found: Vec<Checkout> = listed.iter().map(checkout).filter(|found| !found.id.is_empty()).collect();
    if !found.is_empty() {
        return found;
    }
    vec![Checkout {
        id: String::new(),
        name: String::new(),
        directory: fallback.map(Path::to_path_buf),
        kind: String::new(),
        fields: Value::Null,
        read_only: false,
        in_place: false,
    }]
}

pub fn unbound(checkouts: &[Checkout]) -> bool {
    checkouts.iter().all(|checkout| checkout.id.is_empty() && checkout.directory.is_none())
}

pub fn folder(branch: &str, id: &str) -> String {
    if id.is_empty() {
        git::folder_for(branch)
    } else {
        format!("{}--{}", git::folder_for(branch), git::folder_for(id))
    }
}

pub fn folder_of(owner: &str, branch: &str, id: &str) -> String {
    if id.is_empty() && crate::area::enforced() {
        let person = crate::places::names::digest(owner);
        return folder(branch, &person.chars().take(PERSON_LETTERS).collect::<String>());
    }
    folder(branch, id)
}

pub fn described(worktrees: &[Worktree]) -> Option<String> {
    if worktrees.iter().all(|worktree| worktree.checkout.id.is_empty()) {
        return None;
    }
    let fields = crate::kinds::fields(domain::Language::English);
    let mut text = String::from("## Repositories of this task\n");
    for worktree in worktrees {
        let checkout = &worktree.checkout;
        let _ = write!(text, "\n- {}{}: {}", checkout.name, kind_note(&checkout.kind), worktree.path.display());
        if checkout.read_only {
            text.push_str(READ_ONLY_NOTE);
        }
        for field in fields.iter().filter(|field| !field.brief.is_empty()) {
            text.push_str(&brief(checkout, field));
        }
    }
    let closing = crate::kinds::closing();
    if !closing.is_empty() {
        let _ = write!(text, "\n\n{closing}");
    }
    Some(text)
}

fn brief(checkout: &Checkout, field: &crate::kinds::RepositoryField) -> String {
    let shown = if field.kind == crate::kinds::LINES {
        quoted(&checkout.lines(&field.key))
    } else {
        Some(checkout.text(&field.key)).filter(|value| !value.is_empty()).map(|value| format!("`{value}`")).unwrap_or_default()
    };
    if shown.is_empty() {
        return String::new();
    }
    let folder = if field.within.is_empty() { String::new() } else { checkout.text(&field.within) };
    let place = if folder.is_empty() { String::new() } else { format!(" in `{folder}`") };
    format!("\n  - {}{place}: {shown}", field.brief)
}

const READ_ONLY_NOTE: &str = "\n  - Read only: consult it, but never edit, commit, branch or push in it.";

fn kind_note(kind: &str) -> String {
    if kind.is_empty() { String::new() } else { format!(" ({kind} repository)") }
}

pub fn summary(worktree: &Worktree, base: Option<&str>, commit: Option<&str>) -> Value {
    if worktree.checkout.in_place && !worktree.checkout.read_only {
        return json!({
            "id": worktree.checkout.id, "name": worktree.checkout.name, "worktree": worktree.path.to_string_lossy(),
            "inPlace": true,
        });
    }
    if worktree.checkout.read_only {
        return json!({
            "id": worktree.checkout.id, "name": worktree.checkout.name, "worktree": worktree.path.to_string_lossy(),
            "readOnly": true, "changed": false,
        });
    }
    json!({
        "id": worktree.checkout.id, "name": worktree.checkout.name, "worktree": worktree.path.to_string_lossy(),
        "branch": worktree.branch, "base": base, "commit": commit, "changed": base != commit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_worked_in_place_reports_no_branch_base_or_commit() {
        let checkout = Checkout { id: "n".into(), name: "notas".into(), ..Checkout::scratch(Path::new("/w/notas")) };
        let tree = Worktree { checkout, path: PathBuf::from("/w/notas"), branch: String::new() };
        let shown = summary(&tree, Some("abc"), Some("def"));
        assert_eq!(shown, json!({ "id": "n", "name": "notas", "worktree": "/w/notas", "inPlace": true }));
    }

    #[test]
    fn an_item_without_an_application_has_the_default_directory_only() {
        let found = of_input(&json!({ "title": "x" }), Some(Path::new("/padrao")));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].id.as_str(), found[0].directory.as_deref()), ("", Some(Path::new("/padrao"))));
    }

    #[test]
    fn the_application_s_repositories_come_in_order_with_their_commands() {
        crate::kinds::declared_for_tests();
        let input = json!({ "application": { "repositories": [
            { "id": "web", "directory": "/src/web", "kind": "application", "bindings": { "code": { "connection": "c", "value": "acme/web" } },
              "run": "bun dev", "verify": ["bun test", " "] },
            { "id": "app", "directory": "/src/app", "run": ["bun api", " bun web ", ""] },
            { "id": "api", "directory": "/src/api" },
        ] } });
        let found = of_input(&input, Some(Path::new("/padrao")));
        assert_eq!(found.iter().map(|found| found.name.as_str()).collect::<Vec<_>>(), ["acme/web", "app", "api"]);
        assert_eq!(found[0].lines("verify"), ["bun test"]);
        assert_eq!(found[0].lines("run"), ["bun dev"]);
        assert_eq!(found[1].lines("run"), ["bun api", "bun web"]);
        assert!(found[2].lines("run").is_empty());
        assert_eq!(folder("cmd/i1", "web"), "cmd_i1--web");
        assert_eq!(folder("cmd/i1", ""), "cmd_i1");
        let worktrees: Vec<Worktree> = found
            .into_iter()
            .map(|checkout| Worktree { path: PathBuf::from("/w").join(&checkout.id), branch: String::new(), checkout })
            .collect();
        let text = described(&worktrees).expect("described");
        assert!(
            text.contains("acme/web (application repository): /w/web")
                && text.contains("`bun dev`")
                && text.contains("`bun test`")
        );
        assert!(text.contains("  - To run: `bun api`, `bun web`"));
        assert!(text.contains("`AddRepository`") && text.contains("app: /w/app"));
    }

    #[test]
    fn a_read_only_repository_is_consulted_without_branch_or_commit() {
        let input = json!({ "application": { "repositories": [
            { "id": "cfg", "directory": "/src/cfg", "readOnly": true },
            { "id": "api", "directory": "/src/api" },
        ] } });
        let found = of_input(&input, None);
        assert_eq!(found.iter().map(|found| found.read_only).collect::<Vec<_>>(), [true, false]);
        let worktrees: Vec<Worktree> = found
            .into_iter()
            .map(|checkout| Worktree { path: PathBuf::from("/w").join(&checkout.id), branch: "b".into(), checkout })
            .collect();
        let text = described(&worktrees).expect("described");
        assert!(text.contains("cfg: /w/cfg\n  - Read only:"));
        assert!(!text.contains("api: /w/api\n  - Read only:"));
        let consulted = summary(&worktrees[0], Some("a"), Some("a"));
        assert_eq!(consulted["readOnly"], json!(true));
        assert_eq!(consulted["changed"], json!(false));
        assert!(consulted.get("commit").is_none() && consulted.get("branch").is_none());
        assert_eq!(summary(&worktrees[1], Some("a"), Some("b"))["changed"], json!(true));
    }
}
