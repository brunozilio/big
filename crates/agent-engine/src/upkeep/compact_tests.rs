use domain::Effort;
use serde_json::json;

use super::*;
use crate::model::ToolSpec;
use crate::model::scripted::ScriptedModel;

fn last_turn() -> TurnRequest {
    TurnRequest {
        model: "m".into(),
        system: "base + reminder + rules".into(),
        messages: Vec::new(),
        tools: vec![ToolSpec { name: "Read".into(), description: "Reads".into(), schema: json!({}) }],
        effort: Effort::Low,
        max_tokens: 100,
        intent: Default::default(),
    }
}

#[test]
fn the_summary_is_asked_with_the_last_turns_prefix_so_its_cache_is_read() {
    let model = ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("<summary>done</summary>".into())])]);
    let mut history = vec![Message::user("a"), Message::user("b")];
    compact(&model, &last_turn(), &mut history, &platform::Stop::new()).expect("compact");
    let asked = &model.asked()[0];
    assert_eq!(asked.system, last_turn().system);
    assert_eq!(asked.tools, last_turn().tools);
    assert_eq!(asked.messages[..2], [Message::user("a"), Message::user("b")]);
}

#[test]
fn the_latest_messages_are_kept_word_for_word_and_only_the_rest_is_summarized() {
    let model = ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("<summary>early work</summary>".into())])]);
    let call = Block::ToolUse { id: "t".into(), name: "Read".into(), input: json!({}) };
    let result = Block::ToolResult { id: "t".into(), content: "recent".into(), is_error: false };
    let mut history = vec![
        Message::user("x".repeat(8000)),
        Message::assistant(vec![Block::Text("y".repeat(8000))]),
        Message::user("now this"),
        Message::assistant(vec![call]),
        Message { role: crate::transcript::Role::User, blocks: vec![result] },
    ];
    compact(&model, &last_turn(), &mut history, &platform::Stop::new()).expect("compact");
    assert_eq!(model.asked()[0].messages.len(), 3, "the kept messages are not shown to the summary");
    assert_eq!(history.len(), 4);
    assert!(history[0].text().contains("early work") && history[0].text().contains("kept word for word"));
    assert_eq!(history[1].text(), "now this");
}

#[test]
fn a_model_that_calls_a_tool_instead_is_asked_again_without_tools() {
    let call = Block::ToolUse { id: "t".into(), name: "Read".into(), input: json!({}) };
    let model = ScriptedModel::new([
        ScriptedModel::reply(vec![call]),
        ScriptedModel::reply(vec![Block::Text("<summary>done</summary>".into())]),
    ]);
    let mut history = vec![Message::user("a"), Message::user("b")];
    compact(&model, &last_turn(), &mut history, &platform::Stop::new()).expect("compact");
    assert!(model.asked()[1].tools.is_empty());
    assert!(history[0].text().ends_with("done"));
}

#[test]
fn a_session_s_compaction_is_metered_as_a_summary_of_its_item_and_step() {
    use domain::origin::{Attribution, Origin};
    use std::sync::{Arc, Mutex};

    let heard: Arc<Mutex<Vec<domain::EngineEvent>>> = Arc::default();
    let kept = Arc::clone(&heard);
    let sink: Arc<dyn crate::EventSink> = Arc::new(move |_run: domain::RunId, event: domain::EngineEvent| {
        kept.lock().expect("heard").push(event);
    });
    let scripted = ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("<summary>done</summary>".into())])]);
    let metered = crate::meter::Metered {
        api: Arc::new(scripted),
        ledger: Arc::default(),
        provider: domain::ModelProvider::named("scripted"),
        gate: crate::RunGate::new(domain::RunId::new(), sink),
        model: domain::ModelOption::new("m", "M"),
        calls: None,
        budgets: Vec::new(),
        account: String::new(),
        rule: None,
        attribution: Attribution::of_step("i1", "develop", Origin::Step),
        owner: String::new(),
        agent: String::new(),
    };
    let mut history = vec![Message::user("a"), Message::user("b")];
    compact(&metered, &last_turn(), &mut history, &platform::Stop::new()).expect("compact");
    let spent: Vec<Attribution> = heard
        .lock()
        .expect("heard")
        .iter()
        .filter_map(|event| match event {
            domain::EngineEvent::Usage(usage) => Some(usage.attribution.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(spent, [Attribution::of_step("i1", "develop", Origin::Summary)]);
}
