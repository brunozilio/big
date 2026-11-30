use serde_json::{Value, json};

use crate::activation::Script;

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|found| !found.is_empty())
}

fn item_of(id: &str, input: &Value) -> Value {
    let event = &input["event"]["data"];
    json!({
        "id": id,
        "title": text(&input["title"]).or(text(&input["text"])),
        "text": text(&input["text"]),
        "type": text(&input["type"]).or(text(&event["type"])),
        "origin": domain::workflow::reference::origin(input),
    })
}

pub fn hosted_name(repository: &Value) -> String {
    let bindings = repository["bindings"].as_object().into_iter().flatten();
    let mut hosted = bindings.filter(|(capability, _)| connectors::contracts::is_git_host(capability));
    let named = hosted.find_map(|(_, binding)| text(&binding["value"]).map(str::to_owned));
    named.unwrap_or_default()
}

fn repository_of(repository: &Value) -> Value {
    json!({
        "id": repository["id"],
        "kind": repository["kind"],
        "repo": hosted_name(repository),
        "directory": repository["directory"],
        "bindings": repository["bindings"],
    })
}

fn missing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(found) => found.trim().is_empty(),
        _ => false,
    }
}

fn kept(input: &mut Value, key: &str, found: &Value) {
    if !input["git"].is_object() {
        input["git"] = json!({});
    }
    if !input["git"][key].is_object() {
        input["git"][key] = json!({});
    }
    for (name, value) in found.as_object().into_iter().flatten() {
        if missing(&input["git"][key][name]) && !missing(value) {
            input["git"][key][name] = value.clone();
        }
    }
}

pub fn stamp(script: &Script, id: &str, input: &mut Value) {
    let repositories = input["application"]["repositories"].as_array().cloned().unwrap_or_default();
    let item = item_of(id, input);
    let application = json!({ "id": input["application"]["id"], "name": input["application"]["name"] });
    for repository in repositories {
        let Some(key) = text(&repository["id"]).map(str::to_owned) else { continue };
        let asked = json!({ "item": item, "repository": repository_of(&repository), "application": application });
        let found = match script.branch(&asked) {
            Ok(found) if found.as_object().is_some_and(|fields| !fields.is_empty()) => found,
            Ok(_) => continue,
            Err(error) => {
                tracing::warn!(%error, "the workflow's branch rule could not be read");
                continue;
            }
        };
        kept(input, &key, &found);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::resources::Resources;

    fn input(kind: &str, git: Value) -> Value {
        json!({
            "title": "Corrigir o login do App!", "type": kind, "git": git,
            "sources": [{ "kind": "ticket", "subject": "OPS-7" }],
            "application": { "id": "a", "name": "Loja", "repositories": [
                { "id": "r1", "kind": "service", "bindings": { "host": { "value": "acme/web" } } },
                { "id": "r2", "kind": "plain", "bindings": { "host": { "value": "acme/config" } } }
            ] }
        })
    }

    const FLOWING: &str = "import { workflow } from \"sdk\";\nimport { branches } from \"../branches.ts\";\nexport default workflow({ schema_version: 1, name: \"flowing\", branches });\n";

    const PLAIN: &str = "import { workflow } from \"sdk\";\nexport default workflow({ schema_version: 1, name: \"plain\", steps: [] });\n";

    fn stamped(workflow: &str, kind: &str, git: Value) -> Value {
        let repo = tempfile::tempdir().expect("repo");
        std::fs::create_dir_all(repo.path().join("workflows")).expect("workflows");
        std::fs::write(repo.path().join("workflows/flowing.ts"), FLOWING).expect("workflow");
        std::fs::write(repo.path().join("workflows/plain.ts"), PLAIN).expect("workflow");
        std::fs::write(repo.path().join("branches.ts"), crate::tests::BRANCHES).expect("branches");
        let resources = Resources::new(Some(repo.path().to_path_buf()), None, Arc::new(content::builtin_text));
        let script = Script::load(&resources, workflow).expect("workflow");
        let mut found = input(kind, git);
        stamp(&script, "0f3a9c2e", &mut found);
        found["git"].clone()
    }

    #[test]
    fn whatever_the_workflow_s_rule_answers_is_kept_for_each_repository() {
        let git = stamped("flowing", "Bug", Value::Null);
        let steps = json!([{ "from": "next", "into": "main" }]);
        let full =
            json!({ "head": "lane/OPS-7-corrigir-o-login-do-app", "base": "next", "label": "lane", "steps": steps });
        assert_eq!(git["r1"], full);
        assert_eq!(git["r2"], json!({ "head": "lane/OPS-7-corrigir-o-login-do-app", "label": "lane" }));
    }

    #[test]
    fn the_item_type_reaches_the_rule_and_what_the_person_chose_wins() {
        let git = stamped("flowing", "Urgent", json!({ "r1": { "base": "release/2.1" } }));
        assert_eq!(git["r1"]["head"], "urgent/OPS-7-corrigir-o-login-do-app");
        assert_eq!(git["r1"]["base"], "release/2.1");
        assert_eq!(git["r1"]["label"], "urgent");
    }

    #[test]
    fn a_workflow_without_a_branch_rule_leaves_the_git_choices_alone() {
        let git = stamped("plain", "Bug", Value::Null);
        assert_eq!(git, Value::Null);
    }
}
