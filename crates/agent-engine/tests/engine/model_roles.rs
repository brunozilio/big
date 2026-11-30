use std::sync::{Arc, Mutex};

use agent_engine::Engine;
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::sessions::InMemorySessions;
use agent_engine::transcript::Block;
use domain::{EngineEvent, PermissionMode, PromptRequest};

use crate::{Source, finish, model, start};

const OTHER: &str = "other-sub:ot-big";

fn engine(model: &Arc<ScriptedModel>) -> Engine {
    Engine::new(Arc::new(Source(Mutex::new(vec![Arc::clone(model)]))), Arc::new(InMemorySessions::default()))
}

fn request(dir: &tempfile::TempDir, role: &str, chosen: &str) -> PromptRequest {
    agent_engine::providers::install_fixtures();
    let mut request = PromptRequest::plain(dir.path().into(), "Look around", model());
    request.policy.reviewer = domain::Reviewer::Nobody;
    request.session.roles.set(role, Some(chosen.into()));
    request
}

fn searcher(dir: &tempfile::TempDir) {
    let agents = dir.path().join(brand::DIR).join("agents");
    std::fs::create_dir_all(&agents).expect("agents dir");
    let source = "export const spec = { name: \"searcher\", description: \"Searches.\", model: \"explore\" };\nexport default `Search.`;";
    std::fs::write(agents.join("searcher.ts"), source).expect("agent");
}

fn agent_call(kind: &str) -> Block {
    Block::ToolUse {
        id: "agent".into(),
        name: "Agent".into(),
        input: serde_json::json!({"subagent_type": kind, "description": "look", "prompt": "Find the entry point."}),
    }
}

#[test]
fn plan_mode_turns_go_to_the_plan_model_even_on_another_provider() {
    let dir = tempfile::tempdir().expect("dir");
    let scripted = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("A plan.".into())])]));
    let mut request = request(&dir, "plan", OTHER);
    request.policy.permission = PermissionMode::Plan;
    let events = finish(&start(&engine(&scripted), &request));
    assert!(matches!(events.last(), Some(EngineEvent::Completed { .. })), "{events:?}");
    assert_eq!(scripted.asked()[0].model, OTHER);
}

#[test]
fn outside_plan_mode_the_session_model_does_the_work() {
    let dir = tempfile::tempdir().expect("dir");
    let scripted = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Done.".into())])]));
    finish(&start(&engine(&scripted), &request(&dir, "plan", OTHER)));
    assert_eq!(scripted.asked()[0].model, model().id);
}

#[test]
fn an_agent_on_the_explore_tier_runs_on_the_explore_model() {
    let dir = tempfile::tempdir().expect("dir");
    searcher(&dir);
    let scripted = Arc::new(ScriptedModel::new([
        ScriptedModel::reply(vec![agent_call("searcher")]),
        ScriptedModel::reply(vec![Block::Text("It is main.rs.".into())]),
        ScriptedModel::reply(vec![Block::Text("Found it.".into())]),
    ]));
    finish(&start(&engine(&scripted), &request(&dir, "explore", OTHER)));
    let models: Vec<String> = scripted.asked().into_iter().map(|asked| asked.model).collect();
    assert_eq!(models, [model().id.as_str(), OTHER, model().id.as_str()]);
}

#[test]
fn an_agent_on_the_plan_tier_runs_on_the_plan_model() {
    let dir = tempfile::tempdir().expect("dir");
    let agents = dir.path().join(brand::DIR).join("agents");
    std::fs::create_dir_all(&agents).expect("agents dir");
    let architect = "export const spec = { name: \"architect\", description: \"Plans.\", model: \"plan\" };\nexport default `Plan it.`;";
    std::fs::write(agents.join("architect.ts"), architect).expect("agent");
    let scripted = Arc::new(ScriptedModel::new([
        ScriptedModel::reply(vec![agent_call("architect")]),
        ScriptedModel::reply(vec![Block::Text("Step one.".into())]),
        ScriptedModel::reply(vec![Block::Text("Planned.".into())]),
    ]));
    finish(&start(&engine(&scripted), &request(&dir, "plan", OTHER)));
    assert_eq!(scripted.asked()[1].model, OTHER);
}

#[test]
fn the_session_s_fallbacks_take_over_when_the_model_is_busy() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join(brand::DIR);
    std::fs::create_dir_all(&root).expect("settings dir");
    std::fs::write(root.join("settings.json"), r#"{"fallbackModel":"from-settings"}"#).expect("settings");
    let scripted = Arc::new(ScriptedModel::new([
        Err(agent_engine::model::ModelError::Overloaded("429".into())),
        ScriptedModel::reply(vec![Block::Text("Done.".into())]),
    ]));
    let mut request = PromptRequest::plain(dir.path().into(), "go", model());
    request.policy.reviewer = domain::Reviewer::Nobody;
    request.session.fallbacks = vec![OTHER.into()];
    finish(&start(&engine(&scripted), &request));
    assert_eq!(scripted.asked()[1].model, OTHER, "the session's chain wins over the settings file");
}

const RENAMED: &str = r#"export const tiers = [
  { name: "session", aliases: ["main"], session: true },
  { name: "think", aliases: ["plan"], modes: ["plan"], agents: ["Plan"] },
  { name: "look", aliases: ["explore"], fallback: "chores" },
  { name: "chores", aliases: ["small"], purposes: ["background"], weight: "light" },
  { name: "review", fallback: "think" },
];"#;

fn declared(source: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::write(folder.path().join("model-tiers.ts"), source).expect("tiers");
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    folder
}

fn asked(request: &PromptRequest, replies: &[&str]) -> Vec<String> {
    let mut script: Vec<_> =
        replies.iter().map(|kind| ScriptedModel::reply(vec![agent_call(kind)])).collect();
    script.extend((0..=replies.len()).map(|_| ScriptedModel::reply(vec![Block::Text("Done.".into())])));
    let scripted = Arc::new(ScriptedModel::new(script));
    finish(&start(&engine(&scripted), request));
    scripted.asked().into_iter().map(|asked| asked.model).collect()
}

#[test]
fn a_stored_role_under_a_tier_s_old_name_serves_plan_mode_after_the_tier_is_renamed() {
    let _folder = declared(RENAMED);
    let dir = tempfile::tempdir().expect("dir");
    let mut request = request(&dir, "plan", OTHER);
    request.policy.permission = PermissionMode::Plan;
    assert_eq!(asked(&request, &[]), [OTHER]);
}

#[test]
fn an_agent_naming_a_tier_s_old_name_runs_on_the_renamed_tier() {
    let _folder = declared(RENAMED);
    let dir = tempfile::tempdir().expect("dir");
    searcher(&dir);
    assert_eq!(asked(&request(&dir, "look", OTHER), &["searcher"])[1], OTHER);
}

#[test]
fn a_session_on_an_added_tier_runs_on_the_model_of_its_fallback() {
    let _folder = declared(RENAMED);
    let dir = tempfile::tempdir().expect("dir");
    let mut request = request(&dir, "think", OTHER);
    request.session.tier = Some("review".into());
    assert_eq!(asked(&request, &[]), [OTHER]);
}

#[test]
fn a_purpose_no_tier_declares_runs_on_the_session_s_model() {
    let _folder = declared(r#"export const tiers = [{ name: "main", session: true }, { name: "plan", agents: ["Plan"] }];"#);
    let dir = tempfile::tempdir().expect("dir");
    searcher(&dir);
    let mut request = request(&dir, "plan", OTHER);
    request.policy.permission = PermissionMode::Plan;
    assert!(asked(&request, &["searcher"]).iter().all(|model| *model == model_id()));
}

#[test]
fn an_older_copy_of_the_tiers_still_sends_plan_mode_to_the_plan_model() {
    let _folder = declared(r#"export const tiers = [{ name: "main", session: true }, { name: "plan" }, { name: "mine" }];"#);
    let dir = tempfile::tempdir().expect("dir");
    let mut request = request(&dir, "plan", OTHER);
    request.policy.permission = PermissionMode::Plan;
    assert_eq!(asked(&request, &[]), [OTHER]);
}

fn model_id() -> String {
    model().id
}
