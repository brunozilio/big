use domain::Language;
use serde_json::json;

use super::{PickSpec, declared, read};
use crate::descriptor::Presentation;

fn spec(raw: serde_json::Value) -> PickSpec {
    read(&[raw]).into_iter().next().unwrap_or_default()
}

#[test]
fn args_fill_the_query_and_drop_an_unbound_field() {
    let pick = spec(json!({ "key": "a", "capability": "tracker", "action": "tracker.search", "args": { "query": "{query}", "limit": 20, "project": "{bound}" } }));
    assert_eq!(pick.args("login", "APP"), json!({ "query": "login", "limit": 20, "project": "APP" }));
    assert_eq!(pick.args("login", ""), json!({ "query": "login", "limit": 20 }));
}

#[test]
fn rows_map_the_declared_fields_and_filter_locally_when_the_action_does_not_search() {
    let pick = spec(json!({
        "key": "pull", "capability": "code", "action": "code.pull_requests", "args": { "repo": "{bound}" },
        "row": { "key": "ref", "title": "title", "detail": "head", "muted": "draft" },
    }));
    let found = json!([
        { "ref": "acme/web#1", "title": "Checkout", "head": "feat/checkout", "draft": true },
        { "ref": "acme/web#2", "title": "Frete", "head": "fix/frete", "draft": false },
        { "title": "sem chave" },
    ]);
    let all = pick.rows(&found, "");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0], json!({ "key": "acme/web#1", "title": "Checkout", "detail": "feat/checkout", "badge": false, "default": false, "muted": true }));
    assert_eq!(pick.rows(&found, "FRETE").len(), 1);
}

#[test]
fn rows_come_from_the_declared_list_and_the_badge_field() {
    let pick = spec(json!({
        "key": "issue", "capability": "tracker", "action": "tracker.search", "args": { "query": "{query}" }, "list": "issues",
        "row": { "key": "ref", "title": "title" }, "badge": { "field": "sprint", "label": "Na sprint" },
    }));
    let rows = pick.rows(&json!({ "issues": [{ "ref": "APP-1", "title": "Login", "sprint": true }] }), "nada");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["badge"], json!(true));
}

#[test]
fn the_connector_replaces_a_default_by_key_hides_one_and_only_offered_capabilities_count() {
    let defaults = vec![
        spec(json!({ "key": "issue", "capability": "tracker", "action": "tracker.search", "label": "padrão" })),
        spec(json!({ "key": "branch", "capability": "code", "action": "code.branches" })),
        spec(json!({ "key": "pull", "capability": "code", "action": "code.pull_requests" })),
    ];
    let look = Presentation {
        picks: vec![
            json!({ "key": "issue", "capability": "tracker", "action": "tracker.search", "label": "minha" }),
            json!({ "key": "pull", "hidden": true }),
            json!({ "key": "task", "capability": "tracker", "action": "tracker.search" }),
        ],
        ..Presentation::default()
    };
    let keys: Vec<String> = declared(&look, &["tracker".to_owned()], &defaults).into_iter().map(|spec| spec.key).collect();
    assert_eq!(keys, ["issue", "task"]);
    let shown = declared(&look, &["tracker".to_owned()], &defaults)[0].shown(Language::Portuguese, "Jira");
    assert_eq!(shown["label"], json!("minha"));
    let code: Vec<String> = declared(&look, &["code".to_owned()], &defaults).into_iter().map(|spec| spec.key).collect();
    assert_eq!(code, ["branch"]);
}

#[test]
fn labels_follow_the_language_and_name_the_provider() {
    let pick = spec(json!({ "key": "issue", "capability": "tracker", "action": "tracker.search", "label": { "en": "Import {provider} issue", "es": "x", "pt": "Importar issue do {provider}" } }));
    assert_eq!(pick.shown(Language::English, "Jira")["label"], json!("Import Jira issue"));
    assert_eq!(pick.shown(Language::Portuguese, "Jira")["label"], json!("Importar issue do Jira"));
    assert_eq!(pick.shown(Language::Portuguese, "Jira")["searches"], json!(false));
}

#[test]
fn the_shipped_defaults_cover_issue_pull_request_and_branch() {
    let keys: Vec<String> = super::defaults().into_iter().map(|spec| spec.key).collect();
    assert_eq!(keys, ["issue", "pull", "branch"]);
}

#[test]
fn a_declared_kind_names_itself_in_the_language() {
    let pick = spec(json!({ "key": "task", "capability": "tracker", "action": "tracker.search", "becomes": { "source": "task", "label": { "en": "Task", "es": "Tarea", "pt": "Tarefa" } } }));
    assert_eq!(pick.source(), Some("task"));
    assert_eq!(pick.shown(Language::English, "X")["becomes"], json!({ "source": "task", "label": "Task" }));
    assert_eq!(spec(json!({ "key": "b", "becomes": "base" })).source(), None);
}
