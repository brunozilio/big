use app::{AgentAsk, AskId, AskKind, Decision, EngineEvent};
use ratatui::crossterm::event::KeyCode;

use super::app::App;
use super::tests::{chat, finished, press, screen, send, slow, started, type_text, until};

fn permission(id: &str, subject: &str) -> EngineEvent {
    EngineEvent::Asked(AgentAsk { id: AskId(id.into()), kind: AskKind::permission("Bash", subject, true) })
}

fn script(events: Vec<EngineEvent>) -> Vec<EngineEvent> {
    let mut all = vec![started("s")];
    all.extend(events);
    all.extend([EngineEvent::TextDelta("thanks".into()), EngineEvent::TextDelta(".".into()), finished()]);
    all
}

fn asked(events: Vec<EngineEvent>) -> (App, agent_engine::fake::FakeEngine, tempfile::TempDir) {
    let engine = slow(script(events));
    let (mut app, data) = chat(&engine);
    send(&mut app, "ask me");
    until(&mut app, |app| app.ask.is_some());
    (app, engine, data)
}

#[test]
fn a_permission_is_shown_with_its_keys_and_answered_on_screen() {
    let (mut app, engine, _data) = asked(vec![permission("a-1", "cargo test")]);
    let asking = screen(&app);
    assert!(asking.contains("Allow Bash: cargo test?") && asking.contains("(y)") && asking.contains("(a)"), "{asking}");
    assert!(asking.contains("waits for your answer") && !asking.contains("Working…"), "{asking}");
    assert!(app.turn.started.is_some_and(|watch| watch.is_paused()), "the clock stops meanwhile");
    type_text(&mut app, "y");
    assert!(app.turn.started.is_some_and(|watch| !watch.is_paused()));
    until(&mut app, |app| !app.busy());
    assert_eq!(engine.answers(), [(AskId("a-1".into()), Decision::Allow)]);
}

#[test]
fn a_refusal_carries_what_to_do_instead_typed_or_pasted() {
    let (mut app, engine, _data) = asked(vec![permission("a-1", "rm -rf build")]);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    super::keys::paste(&mut app, "use ");
    type_text(&mut app, "cargo clean");
    assert!(screen(&app).contains("> use cargo clean"), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    until(&mut app, |_| !engine.answers().is_empty());
    assert_eq!(engine.answers(), [(AskId("a-1".into()), Decision::DenyWith("use cargo clean".into()))]);
}

#[test]
fn a_question_that_is_withdrawn_or_answered_elsewhere_closes_here() {
    for then in [
        EngineEvent::AskWithdrawn(AskId("a-1".into())),
        EngineEvent::Answered { ask: AskId("a-1".into()), decision: Decision::Allow },
    ] {
        let (mut app, engine, _data) = asked(vec![permission("a-1", "ls"), then]);
        until(&mut app, |app| app.ask.is_none());
        assert!(app.busy() && app.turn.started.is_some_and(|watch| !watch.is_paused()));
        assert!(engine.answers().is_empty());
    }
}

#[test]
fn two_questions_at_once_wait_for_each_other() {
    let (mut app, engine, _data) = asked(vec![permission("a-1", "first"), permission("a-2", "second")]);
    until(&mut app, |app| app.asks.len() == 1);
    assert!(screen(&app).contains("first?") && screen(&app).contains("1 more waiting"), "{}", screen(&app));
    type_text(&mut app, "y");
    assert!(screen(&app).contains("second?"), "{}", screen(&app));
    type_text(&mut app, "n");
    until(&mut app, |app| !app.busy());
    assert_eq!(engine.answers(), [(AskId("a-1".into()), Decision::Allow), (AskId("a-2".into()), Decision::Deny)]);
}

#[test]
fn a_question_shows_its_options_and_takes_several() {
    let choice = |label: &str| domain::Choice { label: label.into(), description: format!("about {label}") };
    let question = domain::Question {
        header: "h".into(),
        text: "Which ones?".into(),
        options: vec![choice("one"), choice("two")],
        multi: true,
    };
    let kind = AskKind::Questions(vec![question]);
    let (mut app, engine, _data) = asked(vec![EngineEvent::Asked(AgentAsk { id: AskId("q".into()), kind })]);
    let shown = screen(&app);
    for expected in ["Which ones?", "1. [ ] one  about one", "3. ", "Something else", "Enter confirms · esc skips"] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
    type_text(&mut app, "21");
    assert!(screen(&app).contains("[x] two"), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    until(&mut app, |_| !engine.answers().is_empty());
    assert_eq!(engine.answers(), [(AskId("q".into()), Decision::Answer(vec![vec![0, 1]]))]);
}

#[test]
fn the_prompt_keeps_what_was_typed_while_a_question_waits() {
    let engine = slow(script(vec![permission("a-1", "ls")]));
    let (mut app, _data) = chat(&engine);
    send(&mut app, "ask me");
    type_text(&mut app, "half");
    until(&mut app, |app| app.ask.is_some());
    type_text(&mut app, "y");
    assert_eq!(app.prompt.input.text(), "half");
}
