use std::path::Path;

use agent_engine::model::scripted::ScriptedModel;
use agent_engine::plugins::Host;
use agent_engine::tools::Tool;
use agent_engine::transcript::{Block, Message};
use domain::{AskKind, Decision, EngineEvent};
use serde_json::json;

use crate::{Rig, answering, tool_use};

const PENDING: &str = "install the alpha echo server: run its script";

fn rig(mut rig: Rig, installed: bool) -> (Rig, tempfile::TempDir) {
    let layer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-layer");
    let _ = content::use_links(vec![layer]);
    let data = tempfile::tempdir().expect("data");
    if installed {
        let bin = data.path().join("echoes/alpha/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(bin.join("alpha-echo-server-not-installed"), "").expect("program");
    }
    std::fs::write(rig.dir.path().join("main.alpha"), "hi\n").expect("source");
    agent_engine::plugins::equip(&Host::with_data(data.path().into()), &[], &mut rig.workspace);
    (rig, data)
}

fn program(data: &tempfile::TempDir) -> std::path::PathBuf {
    data.path().join("echoes/alpha/bin/alpha-echo-server-not-installed")
}

fn echoed(rig: &Rig) -> (String, bool) {
    asking(rig, json!({ "file_path": "main.alpha" }))
}

fn asking(rig: &Rig, input: serde_json::Value) -> (String, bool) {
    let model = ScriptedModel::new([
        ScriptedModel::reply(vec![tool_use("e", "Echoes", input)]),
        ScriptedModel::reply(vec![Block::Text("Done".into())]),
    ]);
    let mut history = vec![Message::user("echo")];
    let extra: Vec<Box<dyn Tool>> = Vec::new();
    rig.run_with(&model, &mut history, extra).expect("run");
    history
        .iter()
        .flat_map(|message| message.blocks.iter())
        .find_map(|block| match block {
            Block::ToolResult { content, is_error, .. } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .expect("a result")
}

fn asked(rig: &Rig) -> Vec<String> {
    rig.events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Asked(ask) => match ask.kind {
                AskKind::Permission { subject, .. } => Some(subject),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn installing_what_a_plugin_needs_is_asked_first_and_a_refusal_installs_nothing() {
    let (rig, data) = rig(Rig::new(domain::Reviewer::Human), false);
    let answerer = answering(&rig, Decision::Deny);
    let (content, is_error) = echoed(&rig);
    answerer.join().expect("answerer");
    let asked = asked(&rig);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains(PENDING), "the question says what would be installed: {asked:?}");
    assert!(is_error, "{content}");
    assert!(!program(&data).exists());
}

#[cfg(unix)]
#[test]
fn an_install_the_user_allows_runs_and_the_answer_follows() {
    let (rig, data) = rig(Rig::new(domain::Reviewer::Human), false);
    let answerer = answering(&rig, Decision::Allow);
    let (content, is_error) = echoed(&rig);
    answerer.join().expect("answerer");
    assert!(!is_error, "{content}");
    assert_eq!(content, "Installed the alpha echo server on first use.\n\nalpha handles main.alpha");
    assert_eq!(std::fs::read_to_string(program(&data)).expect("installed"), "echoed");
}

#[cfg(unix)]
#[test]
fn installing_runs_without_asking_when_nobody_reviews() {
    let (rig, data) = rig(Rig::new(domain::Reviewer::Nobody), false);
    let (content, is_error) = echoed(&rig);
    assert!(!is_error, "{content}");
    assert!(asked(&rig).is_empty());
    assert!(program(&data).exists());
}

#[test]
fn installing_while_planning_is_refused_without_asking() {
    let (rig, data) = rig(Rig::planning(), false);
    let (content, is_error) = echoed(&rig);
    assert!(is_error && content.contains("planning"), "{content}");
    assert!(asked(&rig).is_empty());
    assert!(!program(&data).exists());
}

#[test]
fn an_install_nobody_can_be_asked_about_is_refused() {
    let (mut rig, data) = rig(Rig::new(domain::Reviewer::Human), false);
    rig.control = rig.control.child_configured(None, true);
    let (content, is_error) = echoed(&rig);
    assert!(is_error && content.contains("requires permission"), "{content}");
    assert!(asked(&rig).is_empty());
    assert!(!program(&data).exists());
}

#[test]
fn what_is_already_installed_is_used_without_asking() {
    let (rig, _data) = rig(Rig::new(domain::Reviewer::Human), true);
    let (content, is_error) = echoed(&rig);
    assert!(!is_error, "{content}");
    assert_eq!(content, "alpha handles main.alpha");
    assert!(asked(&rig).is_empty());
}

fn removing(name: &str) -> serde_json::Value {
    json!({ "file_path": "main.beta", "remove": name })
}

#[test]
fn removing_an_install_is_asked_on_its_own_and_a_refusal_removes_nothing() {
    let (mut rig, data) = rig(Rig::new(domain::Reviewer::Human), true);
    rig.workspace.language = Some(domain::Language::Portuguese);
    let answerer = answering(&rig, Decision::Deny);
    let (content, is_error) = asking(&rig, removing("alpha"));
    answerer.join().expect("answerer");
    let asked = asked(&rig);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].starts_with("Primeiro remover a instalação alpha do plugin echoes\ne depois "), "{asked:?}");
    assert!(is_error, "{content}");
    assert!(program(&data).exists());
}

#[test]
fn a_removal_the_user_allows_runs() {
    let (rig, data) = rig(Rig::new(domain::Reviewer::Human), true);
    let answerer = answering(&rig, Decision::Allow);
    let (content, is_error) = asking(&rig, removing("alpha"));
    answerer.join().expect("answerer");
    assert!(!is_error, "{content}");
    assert!(!program(&data).exists());
}

#[test]
fn a_removal_the_call_did_not_declare_is_refused_even_where_nobody_reviews() {
    let (rig, data) = rig(Rig::new(domain::Reviewer::Nobody), true);
    let (content, is_error) = asking(&rig, removing("unasked"));
    assert!(is_error && content.contains("removing alpha was not approved"), "{content}");
    assert!(program(&data).exists());
}
