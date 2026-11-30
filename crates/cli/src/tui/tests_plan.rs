use agent_engine::fake::FakeEngine;
use app::{EngineEvent, PermissionMode};
use domain::{AgentAsk, AskId, AskKind, SessionId, ToolCall};
use ratatui::crossterm::event::KeyCode;

use super::app::App;
use super::tests::{chat, press, screen, slow, type_text, until};

fn script(after: Vec<EngineEvent>) -> Vec<EngineEvent> {
    let mut events = vec![
        EngineEvent::SessionStarted(SessionId("s".into())),
        EngineEvent::ToolStarted(ToolCall::new("p1", "ExitPlanMode", "")),
        EngineEvent::Asked(AgentAsk {
            id: AskId("p".into()),
            kind: AskKind::Plan { plan: "## Approach\n1. Write the landing page".into() },
        }),
    ];
    events.extend(after);
    events.push(EngineEvent::Completed { duration_ms: 5, cost_usd: None });
    events
}

fn planning(engine: &FakeEngine) -> (App, tempfile::TempDir) {
    let (mut app, data) = chat(engine);
    app.session.set_mode(PermissionMode::Plan);
    type_text(&mut app, "plan the site");
    press(&mut app, KeyCode::Enter);
    until(&mut app, |app| app.ask.is_some());
    (app, data)
}

#[test]
fn the_plan_shows_in_a_box_and_approving_it_switches_the_mode() {
    let engine = slow(script(vec![
        EngineEvent::ModeChanged(PermissionMode::Auto),
        EngineEvent::ToolResult { id: "p1".into(), output: "approved".into(), failed: false },
        EngineEvent::ToolFinished { id: "p1".into() },
        EngineEvent::TextDelta("Writing it now.".into()),
    ]));
    let (mut app, _data) = planning(&engine);

    let shown = screen(&app);
    for expected in
        ["Ready to code?", "╭", "Write the landing page", "1. Yes, and work on its own", "No, keep planning"]
    {
        assert!(shown.contains(expected), "{expected}:\n{shown}");
    }
    assert!(!shown.contains("ExitPlanMode"), "the plan stands for the tool call:\n{shown}");

    press(&mut app, KeyCode::Enter);
    until(&mut app, |app| !app.turn.busy());
    assert_eq!(app.mode(), PermissionMode::Auto);
    let shown = screen(&app);
    assert!(shown.contains("User approved the plan"), "{shown}");
    assert!(shown.contains("Scripted · auto"), "{shown}");
}

#[test]
fn a_long_plan_scrolls_with_page_keys_while_it_waits_for_approval() {
    let plan: String = (1..=40).map(|step| format!("{step}. Step number {step}\n")).collect();
    let engine = slow(vec![
        EngineEvent::SessionStarted(SessionId("s".into())),
        EngineEvent::ToolStarted(ToolCall::new("p1", "ExitPlanMode", "")),
        EngineEvent::Asked(AgentAsk { id: AskId("p".into()), kind: AskKind::Plan { plan } }),
        EngineEvent::Completed { duration_ms: 5, cost_usd: None },
    ]);
    let (mut app, _data) = planning(&engine);
    assert!(!screen(&app).contains("Step number 1\u{20}"), "{}", screen(&app));

    for _ in 0..5 {
        press(&mut app, KeyCode::PageUp);
    }
    let shown = screen(&app);
    assert!(shown.contains("Step number 1\u{20}"), "{shown}");
    assert!(app.ask.is_some(), "scrolling leaves the plan waiting");

    for _ in 0..5 {
        press(&mut app, KeyCode::PageDown);
    }
    assert!(screen(&app).contains("Step number 40"), "{}", screen(&app));
}

#[test]
fn keeping_on_planning_is_marked_on_the_plan() {
    let engine =
        slow(script(vec![EngineEvent::ToolResult { id: "p1".into(), output: "keep planning".into(), failed: true }]));
    let (mut app, _data) = planning(&engine);

    press(&mut app, KeyCode::Esc);
    until(&mut app, |app| !app.turn.busy());
    assert_eq!(app.mode(), PermissionMode::Plan);
    assert!(screen(&app).contains("Kept planning"), "{}", screen(&app));
}

#[test]
fn the_chat_follows_the_agent_into_plan_mode() {
    let engine = slow(vec![
        EngineEvent::SessionStarted(SessionId("s".into())),
        EngineEvent::ToolStarted(ToolCall::new("e1", "EnterPlanMode", "")),
        EngineEvent::ModeChanged(PermissionMode::Plan),
        EngineEvent::ToolFinished { id: "e1".into() },
        EngineEvent::Completed { duration_ms: 5, cost_usd: None },
    ]);
    let (mut app, _data) = chat(&engine);
    type_text(&mut app, "big change");
    press(&mut app, KeyCode::Enter);
    until(&mut app, |app| !app.turn.busy());
    assert_eq!(app.mode(), PermissionMode::Plan);
    assert!(screen(&app).contains("Entered plan mode"), "{}", screen(&app));
}
