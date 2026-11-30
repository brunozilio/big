#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use serde_json::json;
use support::World;

const REPORT: &str = r#"import { workflow } from "sdk";
export default workflow({ name: "report", async run(ctx) { return await ctx.waitHuman([]); } });
"#;

const RULE: &str = r#"export function interpret({ phrase }) {
    return phrase === "weekly" ? { cron: "0 9 * * 1", zone: "America/Sao_Paulo", summary: "Monday" } : null;
}"#;

const STARTERS: &str = r#"export function routines() {
    return [{ id: "weekly", workflow: "report", text: "weekly" }, { id: "gone", workflow: "nowhere", text: "weekly" }];
}"#;

fn with_a_report() {
    let folder = tempfile::tempdir().map(tempfile::TempDir::keep).expect("folder");
    for (path, text) in [("workflows/report.ts", REPORT), ("routines/interpret.ts", RULE), ("routines/starters/office.ts", STARTERS)] {
        let path = folder.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("file");
    }
    let _ = content::use_folder(folder);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phrase_comes_back_as_a_cron_to_confirm_and_a_routine_is_created_edited_and_canceled() {
    with_a_report();
    let world = World::with(&[("workflows/report.ts", REPORT)], support::script()).await;
    let asked = json!({ "text": "weekly" });
    let (status, read) = world.send(Method::POST, "/api/routines/interpret", Some(asked)).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["interpreted"]["cron"], "0 9 * * 1");
    assert_eq!(read["interpreted"]["zone"], "America/Sao_Paulo");
    assert_eq!(read["confirm"], true);
    let unclear = world.send(Method::POST, "/api/routines/interpret", Some(json!({ "text": "whenever" }))).await;
    assert_eq!(unclear.0, StatusCode::BAD_REQUEST);
    assert!(world.get("/api/routines").await["routines"].as_array().is_some_and(Vec::is_empty), "nothing was applied");

    let body =
        json!({ "title": "Varredura", "workflow": "report", "cron": "0 9 * * 1", "zone": "America/Sao_Paulo" });
    let (status, made) = world.send(Method::POST, "/api/routines", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!((made["version"].as_u64(), made["status"].as_str()), (Some(1), Some("active")));
    let id = made["id"].as_str().expect("id").to_owned();
    let mut edited = body.clone();
    edited["version"] = json!(1);
    edited["cron"] = json!("0 10 * * 1");
    let (status, second) = world.send(Method::PUT, &format!("/api/routines/{id}"), Some(edited.clone())).await;
    assert_eq!((status, second["version"].as_u64()), (StatusCode::OK, Some(2)), "{second}");
    let stale = world.send(Method::PUT, &format!("/api/routines/{id}"), Some(edited)).await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    let versions = world.get(&format!("/api/routines/{id}/versions")).await;
    let statuses: Vec<&str> =
        versions["versions"].as_array().expect("versions").iter().filter_map(|kept| kept["status"].as_str()).collect();
    assert_eq!(statuses, ["updated", "active"]);
    let bad = json!({ "workflow": "report", "cron": "0 9 * *", "zone": "America/Sao_Paulo" });
    assert_eq!(world.send(Method::POST, "/api/routines", Some(bad)).await.0, StatusCode::BAD_REQUEST);
    let (status, canceled) = world.send(Method::DELETE, &format!("/api/routines/{id}"), None).await;
    assert_eq!((status, canceled["status"].as_str()), (StatusCode::OK, Some("canceled")));
    assert_eq!(world.send(Method::DELETE, "/api/routines/nobody", None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_starters_come_from_the_content_and_only_for_a_workflow_there_is() {
    with_a_report();
    let world = World::with(&[("workflows/report.ts", REPORT)], support::script()).await;
    let listed = world.get("/api/routines/starters").await;
    assert_eq!(listed["interprets"], true);
    let starters = listed["starters"].as_array().expect("starters");
    let office: Vec<&str> = starters
        .iter()
        .filter(|starter| starter["area"] == "office")
        .filter_map(|starter| starter["id"].as_str())
        .collect();
    assert_eq!(office, ["office/weekly"]);
    assert_eq!(starters[0]["cron"], "0 9 * * 1");
}
