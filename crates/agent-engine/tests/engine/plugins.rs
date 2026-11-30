use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_engine::Engine;
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::sessions::InMemorySessions;
use agent_engine::transcript::Block;
use domain::{EngineEvent, PromptRequest};
use serde_json::json;

use crate::{Source, finish, model, start};

fn linked() {
    let layer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-layer");
    let _ = content::use_links(vec![layer]);
}

fn engine(models: Vec<Arc<ScriptedModel>>, data: &Path) -> Engine {
    linked();
    Engine::new(Arc::new(Source(Mutex::new(models))), Arc::new(InMemorySessions::default()))
        .with_plugin_data(data.to_path_buf())
}

fn offered(model: &ScriptedModel) -> Vec<String> {
    agent_engine::tools::repl::within_reach(&model.asked()[0].tools)
}

fn results(model: &ScriptedModel) -> String {
    format!("{:?}", model.asked().last().expect("asked").messages)
}

fn greeted() -> Arc<ScriptedModel> {
    Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Hi".into())])]))
}

#[test]
fn a_plugin_s_facts_offer_its_tool_and_its_line_joins_the_environment() {
    let dir = tempfile::tempdir().expect("dir");
    let data = tempfile::tempdir().expect("data");
    std::fs::write(dir.path().join("a.beta"), "hello\n").expect("file");
    let agent = Arc::new(ScriptedModel::new([
        ScriptedModel::reply(vec![Block::ToolUse { id: "e".into(), name: "Echoes".into(), input: json!({"file_path": "a.beta"}) }]),
        ScriptedModel::reply(vec![Block::Text("Found it.".into())]),
    ]));
    let engine = engine(vec![agent.clone()], data.path());
    let events = finish(&start(&engine, &crate::asked_in(dir.path(), "which server")));
    assert!(matches!(events.last(), Some(EngineEvent::Completed { .. })), "{events:?}");
    assert!(offered(&agent).contains(&"Echoes".to_owned()));
    let system = &agent.asked()[0].system;
    let line = system.lines().find(|line| line.starts_with("- Echo servers")).expect("named");
    assert_eq!(line, "- Echo servers (the Echoes tool): alpha (.alpha), beta (.beta)");
    assert!(results(&agent).contains("beta handles a.beta"), "{}", results(&agent));
}

#[test]
fn a_linked_folder_s_note_joins_the_description_of_the_tool_it_names() {
    let dir = tempfile::tempdir().expect("dir");
    let data = tempfile::tempdir().expect("data");
    let agent = greeted();
    finish(&start(&engine(vec![agent.clone()], data.path()), &crate::asked_in(dir.path(), "hi")));
    let asked = agent.asked();
    let told: String = asked[0].tools.iter().map(|tool| tool.description.as_str()).collect();
    assert_eq!(told.matches("Echoes: ask the alpha server first.").count(), 1, "{told}");
    let bash = agent_engine::tools::script_tool::shipped("Bash").expect("Bash");
    assert!(bash.spec.description.ends_with("\n\nEchoes: ask the alpha server first."));
}

#[test]
fn a_project_s_settings_reach_the_plugin_as_a_layer_it_may_not_trust_with_commands() {
    let dir = tempfile::tempdir().expect("dir");
    let data = tempfile::tempdir().expect("data");
    std::fs::create_dir_all(dir.path().join(brand::DIR)).expect("dir");
    let settings = json!({"echoServers": {"alpha": {"disabled": true}, "beta": {"command": "/no/such/beta"}}});
    std::fs::write(dir.path().join(concat!(brand::dir!(), "/settings.json")), settings.to_string()).expect("settings");
    let agent = greeted();
    let engine = engine(vec![agent.clone()], data.path());
    finish(&start(&engine, &PromptRequest::plain(dir.path().into(), "hi", model())));
    let system = &agent.asked()[0].system;
    let line = system.lines().find(|line| line.starts_with("- Echo servers")).expect("named");
    assert_eq!(line, "- Echo servers (the Echoes tool): beta (.beta)", "alpha off, beta's command untouched");
}

#[test]
fn without_anything_to_offer_the_tool_and_the_line_stay_out() {
    let dir = tempfile::tempdir().expect("dir");
    let data = tempfile::tempdir().expect("data");
    std::fs::create_dir_all(dir.path().join(brand::DIR)).expect("dir");
    let off = json!({"echoServers": {"alpha": {"disabled": true}, "beta": {"disabled": true}}});
    std::fs::write(dir.path().join(concat!(brand::dir!(), "/settings.json")), off.to_string()).expect("settings");
    let agent = greeted();
    let engine = engine(vec![agent.clone()], data.path());
    finish(&start(&engine, &PromptRequest::plain(dir.path().into(), "hi", model())));
    assert!(!offered(&agent).contains(&"Echoes".to_owned()), "{:?}", offered(&agent));
    assert!(!agent.asked()[0].system.contains("Echo servers"));
}
