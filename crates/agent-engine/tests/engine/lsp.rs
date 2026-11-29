use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_engine::Engine;
use agent_engine::lsp::fake::ScriptedServer;
use agent_engine::lsp::install::Install;
use agent_engine::lsp::{Installer, LanguageServer, LspPool, Starter};
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::sessions::InMemorySessions;
use agent_engine::transcript::Block;
use domain::lsp::ServerSpec;
use domain::{EngineEvent, PromptRequest};
use serde_json::json;

use crate::{Source, finish, model, start};

fn linked() {
    let layer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/language-layer");
    let _ = content::use_links(vec![layer]);
}

fn engine(models: Vec<Arc<ScriptedModel>>) -> Engine {
    linked();
    Engine::new(Arc::new(Source(Mutex::new(models))), Arc::new(InMemorySessions::default()))
}

fn offered(model: &ScriptedModel) -> Vec<String> {
    agent_engine::tools::repl::within_reach(&model.asked()[0].tools)
}

fn results(model: &ScriptedModel) -> String {
    format!("{:?}", model.asked().last().expect("asked").messages)
}

#[test]
fn the_agent_asks_the_file_s_language_server() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("a.alpha"), "struct Grep;\n").expect("file");
    let server = ScriptedServer::answering([Ok(json!([{"name": "Grep", "kind": 23,
        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 11}}}]))]);
    let agent = Arc::new(ScriptedModel::new([
        ScriptedModel::reply(vec![Block::ToolUse {
            id: "l".into(),
            name: "Outline".into(),
            input: json!({"file_path": "a.alpha"}),
        }]),
        ScriptedModel::reply(vec![Block::Text("Found it.".into())]),
    ]));
    let engine = engine(vec![agent.clone()]).with_language_servers(server.lsp().servers);
    let events = finish(&start(&engine, &crate::asked_in(dir.path(), "outline a.alpha")));
    assert!(matches!(events.last(), Some(EngineEvent::Completed { .. })), "{events:?}");
    assert!(offered(&agent).contains(&"Outline".to_owned()));
    assert!(results(&agent).contains("a.alpha: Grep (line 1)"), "{}", results(&agent));
}

#[test]
fn servers_the_settings_disable_are_not_offered() {
    let dir = tempfile::tempdir().expect("dir");
    let off: serde_json::Map<String, serde_json::Value> = ["alpha-ls", "beta-ls", "gamma-ls"]
        .iter()
        .map(|n| (n.to_string(), json!({"disabled": true})))
        .collect();
    std::fs::create_dir_all(dir.path().join(brand::DIR)).expect("dir");
    std::fs::write(dir.path().join(concat!(brand::dir!(), "/settings.json")), json!({"lspServers": off}).to_string())
        .expect("settings");
    let agent = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Hi".into())])]));
    let engine = engine(vec![agent.clone()]).with_language_servers(ScriptedServer::answering([]).lsp().servers);
    finish(&start(&engine, &PromptRequest::plain(dir.path().into(), "hi", model())));
    assert!(!offered(&agent).contains(&"Outline".to_owned()), "{:?}", offered(&agent));
}

struct NothingInstalled;

impl Starter for NothingInstalled {
    fn find(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn start(&self, _: &ServerSpec, _: &Path, _: &Path, _: &AtomicBool) -> Result<Arc<dyn LanguageServer>, String> {
        Err("not installed".into())
    }
}

struct Only(&'static str);

impl Starter for Only {
    fn find(&self, command: &str) -> Option<PathBuf> {
        (command == self.0).then(|| PathBuf::from("/bin").join(command))
    }
    fn start(&self, _: &ServerSpec, _: &Path, _: &Path, _: &AtomicBool) -> Result<Arc<dyn LanguageServer>, String> {
        Err("not installed".into())
    }
}

#[test]
fn without_an_installed_server_the_tool_is_not_offered() {
    let dir = tempfile::tempdir().expect("dir");
    let agent = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Hi".into())])]));
    let pool = Arc::new(LspPool::new(NothingInstalled, Duration::from_secs(60)));
    let engine = engine(vec![agent.clone()]).with_language_servers(pool);
    finish(&start(&engine, &PromptRequest::plain(dir.path().into(), "hi", model())));
    assert!(!offered(&agent).contains(&"Outline".to_owned()), "{:?}", offered(&agent));
    assert!(!agent.asked()[0].system.contains("Language servers"));
}

struct Offline;

impl Installer for Offline {
    fn install(&self, _: &Install, _: &Path, _: &AtomicBool) -> Result<(), String> {
        Err("offline".into())
    }
}

#[test]
fn servers_it_can_install_are_offered_and_named_in_the_environment() {
    let dir = tempfile::tempdir().expect("dir");
    let data = tempfile::tempdir().expect("data");
    let agent = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Hi".into())])]));
    let pool = LspPool::installing(Only("npm"), Duration::from_secs(60), data.path().into(), Offline);
    let engine = engine(vec![agent.clone()]).with_language_servers(Arc::new(pool));
    finish(&start(&engine, &PromptRequest::plain(dir.path().into(), "hi", model())));
    assert!(offered(&agent).contains(&"Outline".to_owned()), "{:?}", offered(&agent));
    let system = &agent.asked()[0].system;
    let line = system.lines().find(|line| line.starts_with("- Language servers")).expect("named");
    assert!(line.contains("alpha-ls (.alpha)") && line.contains(".betax"), "{line}");
}

#[test]
fn a_file_whose_server_is_missing_is_answered_with_what_to_install() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("a.alpha"), "struct Grep;\n").expect("file");
    let agent = Arc::new(ScriptedModel::new([
        ScriptedModel::reply(vec![Block::ToolUse {
            id: "l".into(),
            name: "Outline".into(),
            input: json!({"file_path": "a.alpha"}),
        }]),
        ScriptedModel::reply(vec![Block::Text("No server.".into())]),
    ]));
    let pool = Arc::new(LspPool::new(Only("gamma-ls"), Duration::from_secs(60)));
    let engine = engine(vec![agent.clone()]).with_language_servers(pool);
    finish(&start(&engine, &crate::asked_in(dir.path(), "outline a.alpha")));
    assert!(results(&agent).contains("alpha-ls is not installed"), "{}", results(&agent));
    let system = &agent.asked()[0].system;
    let line = system.lines().find(|line| line.starts_with("- Language servers")).expect("named");
    assert!(line.contains("gamma-ls") && !line.contains("alpha-ls"), "{line}");
}
