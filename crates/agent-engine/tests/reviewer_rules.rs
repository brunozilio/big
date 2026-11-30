#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::sync::{Arc, Mutex};

use agent_engine::agent::Agent;
use agent_engine::control::Control;
use agent_engine::model::TurnRequest;
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::tools::{self, Workspace};
use agent_engine::transcript::{Block, Message};
use domain::{AskKind, Decision, Effort, EngineEvent};
use serde_json::json;

#[test]
fn without_its_rules_the_reviewer_lets_nothing_go_and_the_user_is_asked() {
    let folder = tempfile::tempdir().expect("content folder");
    std::fs::create_dir(folder.path().join("prompts")).expect("prompts");
    std::fs::write(folder.path().join("prompts/auto-mode.md"), " \n").expect("empty rules");
    assert!(content::use_folder(folder.path().to_path_buf()).is_ok());

    let dir = tempfile::tempdir().expect("dir");
    let workspace = Workspace::new(dir.path());
    let control = Arc::new(
        Control::new(domain::PermissionMode::Auto, Arc::default()).reviewed_by(domain::Reviewer::Model),
    );
    let tools = tools::standard();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let (seen, answering) = (Arc::clone(&asked), Arc::clone(&control));
    let emit = move |event: EngineEvent| {
        if let EngineEvent::Asked(ask) = event {
            if let AskKind::Permission { .. } = &ask.kind {
                seen.lock().expect("asked").push(format!("{:?}", ask.kind));
            }
            let control = Arc::clone(&answering);
            std::thread::spawn(move || {
                for _ in 0..200 {
                    control.answer(&ask.id, Decision::Deny);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            });
        }
    };
    let call = Block::ToolUse { id: "b".into(), name: "Bash".into(), input: json!({ "command": "touch made.txt" }) };
    let model =
        ScriptedModel::new([ScriptedModel::reply(vec![call]), ScriptedModel::reply(vec![Block::Text("Ok.".into())])]);
    let agent = Agent {
        api: &model,
        tools: &tools,
        workspace: &workspace,
        control: &control,
        emit: &emit,
        request: TurnRequest {
            model: "m".into(),
            system: "s".into(),
            messages: Vec::new(),
            tools: Agent::specs(&tools),
            effort: Effort::Medium,
            max_tokens: 1000,
            intent: Default::default(),
        },
        agents: &[],
        depth: 0,
        turn_limit: agent_engine::agent::MAX_TURNS,
    };
    agent.run(&mut vec![Message::user("go")]).expect("run");

    let asked = asked.lock().expect("asked").clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("its rules (prompts/auto-mode.md) are missing"), "{asked:?}");
    assert!(!dir.path().join("made.txt").exists());
    assert_eq!(model.asked().len(), 2, "no model is asked to judge without the rules");
}
