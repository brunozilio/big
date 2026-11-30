use app::EngineEvent;
use domain::ToolCall;
use domain::conversation::Entry;
use ratatui::crossterm::event::KeyCode;

use super::tests::{chat, ctrl, engine, finished, press, prompts, screen, send, slow, started, type_text, until};

fn script() -> Vec<EngineEvent> {
    vec![
        started("s"),
        EngineEvent::ToolStarted(ToolCall::new("t1", "Read", "src/main.rs")),
        EngineEvent::ToolFinished { id: "t1".into() },
        EngineEvent::ToolStarted(ToolCall::new("t2", "Read", "src/lib.rs")),
        EngineEvent::ToolFinished { id: "t2".into() },
        EngineEvent::TextDelta("Done.".into()),
        finished(),
    ]
}

#[test]
fn a_message_typed_while_the_agent_works_reaches_it_in_the_same_run() {
    let engine = slow(script());
    let (mut app, _data) = chat(&engine);
    send(&mut app, "read the code");
    send(&mut app, "also check the docs");
    assert!(screen(&app).contains("also check the docs  (queued)"), "{}", screen(&app));
    until(&mut app, |app| app.turn.queued.is_empty());
    let handed = screen(&app);
    assert!(handed.contains("> also check the docs") && !handed.contains("(queued)"), "{handed}");
    assert!(app.busy(), "handed over within the run");

    until(&mut app, |app| !app.busy());
    assert_eq!(engine.steers(), ["also check the docs"]);
    assert_eq!(prompts(&engine), ["read the code"], "no second prompt");
}

#[test]
fn a_message_the_engine_never_took_is_sent_as_the_next_prompt() {
    let engine = slow(script()).without_steering();
    let (mut app, _data) = chat(&engine);
    send(&mut app, "read the code");
    send(&mut app, "also check the docs");
    until(&mut app, |_| prompts(&engine).len() == 2);
    assert_eq!(prompts(&engine), ["read the code", "also check the docs"]);
}

#[test]
fn esc_or_ctrl_c_interrupts_and_what_was_not_handed_over_comes_back_to_the_prompt() {
    for with_esc in [true, false] {
        let engine = slow(script()).holding_steers();
        let (mut app, _data) = chat(&engine);
        send(&mut app, "read the code");
        send(&mut app, "and the docs");
        if with_esc {
            press(&mut app, KeyCode::Esc);
        } else {
            ctrl(&mut app, 'c');
        }
        until(&mut app, |app| !app.busy());
        assert!(app.transcript.entries.iter().any(|entry| matches!(entry, Entry::Interrupted)));
        assert_eq!(app.prompt.input.text(), "and the docs");
        assert!(!app.ui.quit && prompts(&engine) == ["read the code"]);
    }
}

#[test]
fn leaving_while_the_agent_works_interrupts_it() {
    let engine = slow(script());
    let (mut app, _data) = chat(&engine);
    send(&mut app, "read the code");
    app.leave();
    assert!(!app.busy(), "the run ended before the screen did");
    assert!(app.transcript.entries.iter().any(|entry| matches!(entry, Entry::Interrupted)));
}

#[test]
fn clearing_while_the_agent_works_forgets_what_the_old_run_still_says() {
    let engine = slow(script());
    let (mut app, _data) = chat(&engine);
    send(&mut app, "read the code");
    app.new_session();
    assert!(!app.busy());
    send(&mut app, "start over");
    until(&mut app, |app| !app.busy());
    assert_eq!(prompts(&engine), ["read the code", "start over"]);
    assert!(!app.transcript.entries.iter().any(|entry| matches!(entry, Entry::Interrupted)));
}

#[test]
fn the_bell_rings_when_the_agent_finishes_while_the_terminal_is_elsewhere() {
    let engine = engine(script());
    let (mut app, _data) = chat(&engine);
    send(&mut app, "read the code");
    until(&mut app, |app| !app.busy());
    assert!(!app.ui.bell, "watching: no bell");
    app.ui.focused = false;
    send(&mut app, "again");
    until(&mut app, |app| !app.busy());
    assert!(app.ui.bell);
}

#[test]
fn a_long_paste_shows_folded_and_goes_whole() {
    let engine = engine(script());
    let (mut app, _data) = chat(&engine);
    type_text(&mut app, "explain ");
    let log = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6";
    super::keys::paste(&mut app, log);
    assert_eq!(app.prompt.input.text(), "explain [Pasted text #1 +6 lines]");
    press(&mut app, KeyCode::Enter);
    until(&mut app, |_| !prompts(&engine).is_empty());
    assert_eq!(prompts(&engine), [format!("explain {log}")]);
    assert!(screen(&app).contains("> explain [Pasted text #1 +6 lines]"), "{}", screen(&app));
}

#[test]
fn ctrl_r_finds_an_earlier_prompt() {
    let engine = engine(script());
    let (mut app, _data) = chat(&engine);
    for prompt in ["run the tests", "explain main"] {
        send(&mut app, prompt);
        until(&mut app, |app| !app.busy());
    }
    ctrl(&mut app, 'r');
    type_text(&mut app, "tests");
    assert!(screen(&app).contains("search 'tests': run the tests"), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.prompt.input.text(), "run the tests");
    assert!(app.overlays.search.is_none());
}

#[test]
fn the_arrows_walk_past_a_recalled_command_until_it_is_edited() {
    let engine = engine(script());
    let (mut app, _data) = chat(&engine);
    for prompt in ["first", "/help", "last"] {
        send(&mut app, prompt);
        until(&mut app, |app| !app.busy());
    }
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.prompt.input.text(), "/help");
    press(&mut app, KeyCode::Up);
    assert_eq!(app.prompt.input.text(), "first");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.prompt.input.text(), "last");

    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.prompt.input.text(), "/hel");
    assert!(screen(&app).contains("Show the commands and keys"), "{}", screen(&app));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.prompt.input.text(), "/hel", "an edited command is completed again");
}
