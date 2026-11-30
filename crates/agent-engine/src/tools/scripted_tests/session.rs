use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::shipped;
use crate::model::ToolSpec;
use crate::tools::builtin::schedules;
use crate::tools::tool_search::{Deferred, defer, loaded_names};
use crate::tools::{Effect, Tool, Workspace, peers};

#[test]
fn a_wakeup_is_scheduled_once_clamped_to_its_bounds_and_asks_first() {
    let mut workspace = Workspace::new("/work/api");
    workspace.credentials.client = 7106;
    let wakeup = shipped("ScheduleWakeup");
    let acts = |input: &Value| wakeup.effects(input, &workspace).iter().any(Effect::acts);
    assert!(acts(&Value::Null), "a planted prompt would run unasked");
    assert_eq!(wakeup.effects(&Value::Null, &workspace), [Effect::Spawn(crate::tools::SpawnKind::Schedule)]);
    assert_eq!(wakeup.summary(&json!({ "reason": "the build takes a while" })), "the build takes a while");
    assert_eq!(wakeup.summary(&Value::Null), "");

    let soon = wakeup.run(&json!({ "delaySeconds": 5, "prompt": "check the build" }), &workspace);
    assert!(!soon.is_error, "{}", soon.content);
    assert!(soon.content.starts_with("Wakeup in 60s: wakeup_"), "{}", soon.content);
    assert!(soon.content.ends_with(": check the build"), "{}", soon.content);
    let late = wakeup.run(&json!({ "delaySeconds": 99999.7, "prompt": "later" }), &workspace);
    assert!(late.content.starts_with("Wakeup in 3600s: "), "{}", late.content);
    let listed = schedules::list(7106);
    assert_eq!(listed.len(), 2);
    let local = schedules::local_minute(listed[0].next);
    assert!(soon.content.contains(&format!(", at {local}: ")), "{} {local}", soon.content);

    let missing = wakeup.run(&json!({ "delaySeconds": 90 }), &workspace);
    assert_eq!((missing.content.as_str(), missing.is_error), ("Missing required parameter `prompt`.", true));
    let no_delay = wakeup.run(&json!({ "prompt": "x" }), &workspace);
    assert_eq!(no_delay.content, "Missing required parameter `delaySeconds`.");
    for _ in listed.len()..domain::schedule::MOST {
        schedules::add(7106, "filler", schedules::now() + 600).expect("room");
    }
    let full = wakeup.run(&json!({ "delaySeconds": 90, "prompt": "one more" }), &workspace);
    assert!(full.is_error, "{}", full.content);
    assert_eq!(full.content, format!("At most {} wakeups can be scheduled.", domain::schedule::MOST));
    schedules::forget_client(7106);
}

#[test]
fn list_sessions_names_this_session_and_the_others_with_their_folders() {
    let tool = shipped("ListSessions");
    assert!(tool.spec.description.contains(brand::NAME), "{}", tool.spec.description);
    assert!(!tool.spec.description.contains("{{"), "{}", tool.spec.description);
    let mut workspace = Workspace::new("/work/api");
    workspace.credentials.client = 9411;
    assert!(tool.effects(&Value::Null, &workspace).is_empty());
    assert_eq!(tool.summary(&json!({})), "");
    let alone = tool.run(&json!({}), &workspace);
    assert!(alone.content.starts_with("This session is "), "{}", alone.content);
    peers::register(9411, Path::new("/work/api"));
    peers::register(9412, Path::new("/work/web"));
    let listed = tool.run(&json!({}), &workspace);
    assert!(listed.content.starts_with("This session is api-9411. Others:\n"), "{}", listed.content);
    assert!(listed.content.contains("web-9412 (/work/web)"), "{}", listed.content);
    assert!(!listed.content.contains("api-9411 ("), "{}", listed.content);
    for client in [9411, 9412] {
        peers::forget(client);
    }
}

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
    assert!(crate::tools::standard().iter().any(|tool| tool.spec().name == "ListSessions"));
    assert!(crate::tools::standard().iter().any(|tool| tool.spec().name == "ScheduleWakeup"));
}
