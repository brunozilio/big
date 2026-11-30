use app::EngineEvent;
use domain::usage::{Compaction, ContextUsage};
use domain::{AgentStatus, SessionCommand, ToolCall};

use super::tests::{chat, ctrl, engine, finished, notices, screen, send, sized, started, until};

fn shown(events: &[EngineEvent]) -> String {
    let (mut app, _data) = chat(&engine(Vec::new()));
    events.iter().for_each(|event| app.transcript.apply(event));
    sized(&app, 100, 60)
}

#[test]
fn what_the_run_tells_about_accounts_models_and_refusals_is_shown() {
    let screen = shown(&[
        EngineEvent::AccountSwitched { from: "one".into(), to: "two".into(), model: None },
        EngineEvent::FellBack("Small".into()),
        EngineEvent::Refused { tool: "Bash".into(), reason: "not in this folder".into() },
        EngineEvent::Repeated { tool: "Read".into() },
        EngineEvent::Notice("a word from the run".into()),
        EngineEvent::Compacted(Compaction { before: 10, after: 4, ..Compaction::default() }),
        EngineEvent::Failed("rate limited: too many".into()),
    ]);
    for expected in [
        "going on with two",
        "going on with Small",
        "⊘ Bash: not in this folder",
        "↻ Read was called again",
        "a word from the run",
        "6 tokens freed",
        "✗ rate limited: too many",
        "last run failed",
    ] {
        assert!(screen.contains(expected), "{expected}: {screen}");
    }
}

#[test]
fn an_agent_started_by_the_agent_shows_what_it_does() {
    let step = |id: &str| EngineEvent::AgentEvent {
        index: 1,
        event: Box::new(EngineEvent::ToolStarted(ToolCall::new(id, "Grep", id))),
    };
    let spawned = EngineEvent::AgentSpawned {
        index: 1,
        kind: "explore".into(),
        summary: "look around".into(),
        prompt: String::new(),
    };
    let mut events = vec![spawned, step("one"), step("two"), step("three"), step("four")];
    let running = shown(&events);
    assert!(running.contains("● explore(look around)") && running.contains("Grep(four)"), "{running}");
    assert!(!running.contains("Grep(one)") && running.contains("+1 more tool uses"), "{running}");
    events.push(EngineEvent::AgentUpdate { index: 1, status: AgentStatus::Done { seconds: 1 }, summary: None });
    assert!(shown(&events).contains("Done (4 tool uses)"));
}

#[test]
fn a_tool_shows_its_progress_then_its_result_and_an_edit_its_lines() {
    let started = EngineEvent::ToolStarted(ToolCall::new("t", "Edit", "src/a.rs"));
    let running = shown(&[started.clone(), EngineEvent::ToolProgress { id: "t".into(), line: "halfway".into() }]);
    assert!(running.contains("○ Edit(src/a.rs)") && running.contains("⎿ halfway"), "{running}");
    let output = "Edited src/a.rs · Added 1 lines, removed 1\n    3 - let x = 1;\n    3 + let x = 2;".to_owned();
    let edited = shown(&[
        started,
        EngineEvent::ToolResult { id: "t".into(), output, failed: false },
        EngineEvent::ToolFinished { id: "t".into() },
    ]);
    assert!(edited.contains("3 - let x = 1;") && edited.contains("3 + let x = 2;"), "{edited}");
}

#[test]
fn a_call_without_a_summary_shows_its_arguments() {
    let call = ToolCall::new("t", "Custom", "").with_input(serde_json::json!({ "query": "cats", "limit": 3 }));
    let screen = shown(&[EngineEvent::ToolStarted(call)]);
    assert!(
        screen.contains("Custom(limit: 3, query: cats)") || screen.contains("Custom(query: cats, limit: 3)"),
        "{screen}"
    );
}

#[test]
fn the_end_of_a_turn_says_its_time_its_tokens_and_its_cost() {
    let usage = domain::billing::ModelUsage { output: 1_234, ..Default::default() };
    let done = EngineEvent::Completed { duration_ms: 61_000, cost_usd: Some(0.25) };
    let engine = engine(vec![started("s"), EngineEvent::Usage(usage), EngineEvent::TextDelta("ok".into()), done]);
    let (mut app, _data) = chat(&engine);
    send(&mut app, "go");
    until(&mut app, |app| !app.busy());
    assert!(screen(&app).contains("✓ Done in 1m 01s · ↓ 1.2k tokens · $0.25"), "{}", screen(&app));
}

#[test]
fn context_and_compact_run_on_the_session_and_say_when_there_is_none() {
    let usage = ContextUsage { used: 50_000, window: 200_000, reserved: 20_000, shares: Vec::new() };
    let engine = engine(vec![started("s"), EngineEvent::ContextMeasured(usage), finished()]);
    let (mut app, _data) = chat(&engine);
    send(&mut app, "/context");
    assert_eq!(notices(&app), ["there is no conversation to ask about yet"]);
    send(&mut app, "hello");
    until(&mut app, |app| !app.busy());
    send(&mut app, "/context");
    until(&mut app, |app| !app.busy());
    assert!(notices(&app).iter().any(|text| text.contains("25%")), "{:?}", notices(&app));
    send(&mut app, "/compact the decisions");
    until(&mut app, |app| !app.busy());
    let commands: Vec<_> =
        engine.requests().into_iter().map(|request| (request.session.command, request.prompt.text)).collect();
    assert_eq!(commands[1].0, Some(SessionCommand::MeasureContext));
    assert_eq!(commands[2], (Some(SessionCommand::Compact), "the decisions".to_owned()));
}

#[test]
fn the_tasks_of_the_agent_show_until_hidden() {
    let (mut app, _data) = chat(&engine(Vec::new()));
    let task = |id: &str, status: &str| domain::events::TaskItem {
        id: id.into(),
        subject: format!("task {id}"),
        status: status.into(),
    };
    app.transcript.apply(&EngineEvent::Tasks(vec![task("1", "completed"), task("2", "in_progress")]));
    assert!(screen(&app).contains("1 of 2 done") && screen(&app).contains("● task 2"), "{}", screen(&app));
    ctrl(&mut app, 't');
    assert!(!screen(&app).contains("task 2"));
}
