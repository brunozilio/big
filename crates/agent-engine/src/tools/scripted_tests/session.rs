use std::sync::Arc;

use serde_json::{Value, json};

use super::shipped;
use crate::model::ToolSpec;
use crate::tools::tool_search::{Deferred, defer, loaded_names};
use crate::tools::{Tool, Workspace};

fn spec(name: &str, description: &str) -> ToolSpec {
    ToolSpec { name: name.into(), description: description.into(), schema: json!({"type": "object"}) }
}

fn board() -> Deferred {
    let mut specs: Vec<ToolSpec> = (0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "")).collect();
    specs.extend([
        spec("mcp__board__getBoardIssue", "Get a Board issue by key. Reports how many comments it has."),
        spec("mcp__board__editBoardIssue", "Edit an existing Board issue. Change status with transitionBoardIssue."),
        spec("mcp__board__transitionBoardIssue", "Move a Board issue through its workflow."),
        spec("mcp__board__addCommentToBoardIssue", "Add a comment to a Board issue."),
    ]);
    defer(specs).1.expect("deferred")
}

fn searching(deferred: Deferred) -> Workspace {
    let mut workspace = Workspace::new(".");
    workspace.services.deferred = Some(Arc::new(deferred));
    workspace
}

#[test]
fn a_search_names_the_tools_still_waiting_so_the_next_one_can_select_them() {
    let workspace = searching(board());
    let search = shipped("ToolSearch");
    assert_eq!(search.summary(&json!({"query": "get issue"})), "get issue");
    assert!(search.effects(&Value::Null, &workspace).is_empty());
    let outcome = search.run(&json!({"query": "get issue"}), &workspace);
    assert!(!outcome.is_error, "{}", outcome.content);
    assert!(outcome.content.contains("Not loaded yet"), "{}", outcome.content);
    assert!(outcome.content.contains("mcp__board__transitionBoardIssue"), "{}", outcome.content);
    assert!(outcome.content.contains("select:"), "{}", outcome.content);
    let loaded = loaded_names(&outcome.content);
    assert_eq!(loaded[0], "mcp__board__getBoardIssue", "{loaded:?}");
    assert!(loaded.iter().all(|name| workspace.services.deferred.as_ref().is_some_and(|d| d.is_loaded(name))));
}

#[test]
fn a_search_s_result_says_which_tools_it_loaded_in_the_order_found() {
    let workspace = searching(board());
    let search = shipped("ToolSearch");
    let selected = search.run(&json!({"query": "select:mcp__board__tool9, mcp__board__tool3"}), &workspace);
    assert_eq!(loaded_names(&selected.content), ["mcp__board__tool3", "mcp__board__tool9"]);
    let parameters = "  {\n    \"name\": \"mcp__board__tool3\",\n    \"description\": \"\",\n    \"parameters\": {";
    assert!(selected.content.contains(parameters), "{}", selected.content);
    let loaded: Vec<String> = workspace
        .services
        .deferred
        .as_ref()
        .map(|d| d.loaded())
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(loaded, ["mcp__board__tool3", "mcp__board__tool9"]);
    let ranked = search.run(&json!({"query": "transition de issue e board"}), &workspace);
    assert_eq!(loaded_names(&ranked.content)[0], "mcp__board__transitionBoardIssue", "{}", ranked.content);
    assert_eq!(loaded_names(&ranked.content).len(), 5);
    let short = search.run(&json!({"query": "e de"}), &workspace);
    assert_eq!((short.content.as_str(), short.is_error), ("No tool matches \"e de\".", true));
    assert!(loaded_names(&short.content).is_empty());
}

#[test]
fn a_search_with_everything_loaded_or_no_query_says_so() {
    let search = shipped("ToolSearch");
    let everything = search.run(&json!({"query": "x"}), &Workspace::new("."));
    assert_eq!((everything.content.as_str(), everything.is_error), ("Every tool is already loaded.", true));
    let missing = search.run(&json!({}), &searching(board()));
    assert_eq!(missing.content, "Missing required parameter `query`.");
    let full = searching(board());
    let every: Vec<String> = (0..25).map(|n| format!("mcp__board__tool{n}")).collect();
    let names = ["getBoardIssue", "editBoardIssue", "transitionBoardIssue", "addCommentToBoardIssue"];
    let all = every.into_iter().chain(names.map(|name| format!("mcp__board__{name}"))).collect::<Vec<_>>().join(",");
    let selected = search.run(&json!({"query": format!("select:{all}")}), &full);
    assert!(!selected.content.contains("Not loaded yet"), "{}", selected.content);
    assert_eq!(loaded_names(&selected.content).len(), 29);
}

#[test]
fn the_tool_search_handle_runs_the_shipped_script() {
    let mut workspace = Workspace::new(std::env::temp_dir());
    let search = super::shipped("ToolSearch");
    assert!(!search.offered(&workspace), "offered only when deferring");
    let specs = vec![crate::model::ToolSpec {
        name: "mcp__a__b".into(),
        description: "d".repeat(50_000),
        schema: json!({"type": "object"}),
    }];
    workspace.services.deferred = crate::tools::tool_search::defer(specs).1.map(Arc::new);
    assert!(search.offered(&workspace) == workspace.services.deferred.is_some());
}
