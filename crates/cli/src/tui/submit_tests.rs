use agent_engine::fake::FakeEngine;
use ratatui::crossterm::event::KeyCode;

use super::super::app::App;
use super::super::tests::{chat, engine, finished, notices, press, prompts, send, until};

fn done() -> FakeEngine {
    engine(vec![finished()])
}

fn submit(app: &mut App, text: &str) -> String {
    send(app, text);
    notices(app).pop().expect("a notice")
}

#[test]
fn a_mistyped_command_is_not_sent_and_the_nearest_is_offered() {
    let engine = done();
    let (mut app, _data) = chat(&engine);
    let notice = submit(&mut app, "/modle");
    assert_eq!(notice, "/modle is not a command or skill. Did you mean /model?");
    assert_eq!(app.prompt.input.text(), "/modle", "the typo stays to fix");
    app.prompt.input.clear();
    assert_eq!(submit(&mut app, "/qwertyuiop"), "/qwertyuiop is not a command or skill. /help lists them.");
    app.prompt.input.clear();
    assert!(submit(&mut app, "/mode'l").contains("Did you mean /model?"));
    assert!(engine.requests().is_empty(), "nothing reached the agent");
}

#[test]
fn a_known_command_used_wrongly_shows_how_to_use_it() {
    let engine = done();
    let (mut app, _data) = chat(&engine);
    let notice = submit(&mut app, "/mode sideways");
    assert!(notice.contains("/mode") && notice.contains("auto, ask or plan"), "{notice}");
    assert_eq!(app.prompt.input.text(), "/mode sideways", "kept to fix");
    assert!(engine.requests().is_empty(), "nothing reached the agent");
}

#[test]
fn skills_and_paths_still_reach_the_agent() {
    let engine = done();
    let (mut app, _data) = chat(&engine);
    app.catalog.skills = Some(vec![("tidy".into(), "Tidies".into())]);
    for text in ["/tidy src", "/etc/hosts has a typo?"] {
        send(&mut app, text);
        until(&mut app, |app| !app.busy());
    }
    assert_eq!(prompts(&engine), ["/tidy src", "/etc/hosts has a typo?"]);
    app.catalog.skills = None;
    assert!(submit(&mut app, "/tidy src").starts_with("Still reading the skills"), "not known yet: kept");
    assert_eq!(app.prompt.input.text(), "/tidy src");
}

#[test]
fn help_on_one_command_shows_just_that_command() {
    let (mut app, _data) = chat(&done());
    let notice = submit(&mut app, "/help effort");
    assert!(notice.starts_with("/effort") && !notice.contains("/model"), "{notice}");
    assert!(submit(&mut app, "/help quit").starts_with("/exit"), "an alias explains what it stands for");
    press(&mut app, KeyCode::Esc);
    assert!(submit(&mut app, "/help nothere").contains("is not a command"));
}
