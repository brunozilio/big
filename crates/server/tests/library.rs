#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use support::World;

const DRAFTED: &str = r#"import { workflow } from "sdk";
export default workflow({ schema_version: 1, name: "drafted", steps: [] });
"#;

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

fn with_a_drafted_workflow() {
    let folder = tempfile::tempdir().map(tempfile::TempDir::keep).expect("folder");
    std::fs::create_dir_all(folder.join("workflows")).expect("workflows");
    std::fs::write(folder.join("workflows/drafted.ts"), DRAFTED).expect("drafted");
    std::fs::create_dir_all(folder.join("agents")).expect("agents");
    std::fs::write(folder.join("agents/drafter.ts"), DRAFTER).expect("drafter");
    let _ = content::use_folder(folder);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_library_lists_what_the_content_declares_and_opens_an_agent_as_a_form() {
    with_a_drafted_workflow();
    let world = World::new().await;
    let listed = world.get("/api/library").await;
    let keys: Vec<&str> =
        listed["sections"].as_array().into_iter().flatten().filter_map(|section| section["key"].as_str()).collect();
    assert_eq!(keys, ["agents", "skills", "prompts", "workflows", "triggers", "tools", "styles", "scripts"]);
    let drafted = json!({ "path": "workflows/drafted.ts", "source": "triggers: [on(\"desk.opened\"), on(\"schedule\", { cron: \"0 9 * * *\", zone: \"UTC\" })],\nsteps: [\n    draft({ agent: \"drafter\" }),\n  ],\n" });
    let (status, outline) = world.send(Method::POST, "/api/library/outline", Some(drafted)).await;
    assert_eq!((status, &outline["steps"][0]["agent"]), (StatusCode::OK, &json!("drafter")));
    let scheduled = json!({ "name": "schedule", "line": 1, "cron": "0 9 * * *", "zone": "UTC" });
    assert_eq!(outline["triggers"], json!([{ "name": "desk.opened", "line": 1 }, scheduled]));
    let opened = world.get("/api/library/item?path=agents/drafter.ts").await;
    assert_eq!(opened["mode"], "form");
    assert_eq!(opened["fields"][0]["key"], "avatar.shape");
    assert!(opened["assist"]["ideas"].as_array().is_some_and(|ideas| !ideas.is_empty()), "{opened}");
    let (status, _) = world.send(Method::GET, "/api/library/item?path=../config.toml", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(opened["actions"], json!([]));
    let acted = json!({ "path": "agents/drafter.ts", "action": "approve" });
    let (status, refused) = world.send(Method::POST, "/api/library/act", Some(acted)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_request_streams_back_the_changes_that_fit_the_item() {
    with_a_drafted_workflow();
    let world = World::new().await;
    let asked = json!({
        "path": "agents/drafter.ts", "values": {}, "body": null, "source": null,
        "messages": [{ "role": "user", "text": "muda o nome" }],
    });
    let (status, told) = world.send(Method::POST, "/api/library/assist", Some(asked)).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let text = told.as_str().expect("a stream of events");
    let last = text.lines().filter_map(|line| line.strip_prefix("data:")).next_back().expect("an event");
    let done: Value = serde_json::from_str(last.trim()).expect("json");
    assert_eq!(done["type"], "done", "{text}");
    assert_eq!(done["reply"], "Feito.");
    assert_eq!(done["values"], json!({ "label": "Builder" }));
    let empty = json!({ "path": "agents/drafter.ts", "messages": [] });
    let (status, _) = world.send(Method::POST, "/api/library/assist", Some(empty)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_request_takes_files_and_items_and_refuses_what_it_cannot_find() {
    with_a_drafted_workflow();
    let world = World::new().await;
    let ask = |extra: Value| {
        let mut asked = json!({
            "path": "agents/drafter.ts", "messages": [{ "role": "user", "text": "muda o nome" }], "effort": "high",
        });
        asked.as_object_mut().expect("fields").extend(extra.as_object().expect("extra").clone());
        asked
    };
    let sent = Some(ask(json!({ "items": ["nope"] })));
    let (status, _) = world.send(Method::POST, "/api/library/assist", sent).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let sent = Some(ask(json!({ "attachments": ["ab"], "items": [], "sources": [] })));
    let (status, told) = world.send(Method::POST, "/api/library/assist", sent).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let sent = Some(ask(json!({ "effort": "enormous" })));
    let (status, _) = world.send(Method::POST, "/api/library/assist", sent).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_s_code_is_explained_and_the_tools_of_the_connections_are_listed() {
    with_a_drafted_workflow();
    let world = World::new().await;
    let drafted = json!({ "path": "workflows/drafted.ts", "source": "" });
    let (status, calls) = world.send(Method::POST, "/api/library/hints", Some(drafted)).await;
    assert_eq!(status, StatusCode::OK, "{calls}");
    let named = |name: &str| calls.as_array().into_iter().flatten().find(|call| call["name"] == name).cloned();
    let workflow = named("workflow").expect("workflow");
    let fields = workflow["fields"].as_array().expect("fields");
    let accepts = fields.iter().find(|field| field["name"] == "accepts").expect("accepts");
    assert!(accepts["info"].is_string() && accepts["values"].as_array().is_some_and(|values| !values.is_empty()));
    let triggers = named("on").expect("on");
    assert!(triggers["values"].as_array().is_some_and(|values| !values.is_empty()), "{triggers}");
    let offered: Vec<&str> =
        triggers["values"].as_array().into_iter().flatten().filter_map(|v| v["value"].as_str()).collect();
    let timed = triggers["values"].as_array().into_iter().flatten().find(|value| value["value"] == "schedule");
    let until = timed.and_then(|value| value["more"]["fields"].as_array()?.iter().find(|field| field["name"] == "until"));
    assert!(until.is_some_and(|field| field["info"].is_string() && field["example"].is_string()), "{timed:?}");
    let events = world.get("/api/events").await;
    let platform = events["platform"].as_array().into_iter().flatten().filter_map(|event| event["name"].as_str());
    let connectors = events["connectors"].as_array().into_iter().flatten();
    let declared = connectors.flat_map(|one| one["events"].as_array().into_iter().flatten());
    let names = declared.filter_map(|event| event["name"].as_str()).chain(platform);
    for name in names {
        assert!(offered.contains(&name), "{name} is missing from {offered:?}");
    }
    assert!(workflow["example"].as_str().is_some_and(|code| code.contains("steps: [")), "{workflow}");
    assert!(triggers["example"].as_str().is_some_and(|code| code.starts_with("on(")), "{triggers}");
    let told = calls.as_array().into_iter().flatten().filter(|call| call["within"] == "steps");
    for call in told {
        let name = call["name"].as_str().expect("name");
        assert!(call["example"].as_str().is_some_and(|code| code.starts_with(&format!("{name}("))), "{call}");
    }
    let draft = named("draft").expect("draft");
    let when = draft["fields"].as_array().into_iter().flatten().find(|field| field["name"] == "when").expect("when");
    assert_eq!(when["values"][0]["value"], "success");
    let agent = draft["fields"].as_array().into_iter().flatten().find(|field| field["name"] == "agent").expect("agent");
    let agents: Vec<&str> =
        agent["values"].as_array().into_iter().flatten().filter_map(|v| v["value"].as_str()).collect();
    assert!(agents.contains(&"drafter"), "{agents:?}");
    assert!(world.get("/api/library/tools").await.is_array());
}
