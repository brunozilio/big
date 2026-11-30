use agent_engine::fake::FakeEngine;
use app::{Effort, Model};
use domain::SessionId;
use domain::model::ModelCapabilities;
use ratatui::crossterm::event::KeyCode;

use super::tests::{chat, finished, notices, press, screen, send, start, started, type_text, until};

fn two_models() -> FakeEngine {
    let levels = ModelCapabilities { reasoning_levels: vec!["low".into(), "high".into()], ..Default::default() };
    let thinker = Model { capabilities: Some(levels), ..Model::new("far:thinker", "Thinker") };
    FakeEngine::new(vec![Model::new("keyed:scripted", "Scripted"), thinker], vec![started("s-1"), finished()])
}

#[test]
fn switching_the_model_keeps_the_conversation_and_applies_from_the_next_message() {
    let engine = two_models();
    let (mut app, _data) = chat(&engine);
    send(&mut app, "first");
    until(&mut app, |app| !app.busy());
    assert_eq!(app.session.id(), Some(SessionId("s-1".into())));

    send(&mut app, "/model");
    type_text(&mut app, "far th");
    let shown = screen(&app);
    assert!(shown.contains("❯ Thinker") && !shown.contains("Scripted  keyed"), "the list is filtered: {shown}");
    press(&mut app, KeyCode::Enter);
    assert!(screen(&app).contains("> first"), "the conversation stays on screen");
    assert!(screen(&app).contains("agent · Thinker"), "{}", screen(&app));
    send(&mut app, "second");
    until(&mut app, |app| !app.busy());

    let sent: Vec<(String, Option<SessionId>)> =
        engine.requests().into_iter().map(|request| (request.session.model.id, request.session.resume)).collect();
    let session = Some(SessionId("s-1".into()));
    assert_eq!(sent, [("keyed:scripted".into(), None), ("far:thinker".into(), session)]);
}

#[test]
fn a_model_is_named_on_the_command_and_an_unknown_one_says_so() {
    let (mut app, _data) = chat(&two_models());
    send(&mut app, "/model thinker");
    assert_eq!(app.model().map(|model| model.id.as_str()), Some("far:thinker"));
    send(&mut app, "/model nope");
    assert!(notices(&app).contains(&"No model named nope. /model lists them.".to_owned()));
}

#[test]
fn a_model_asked_on_the_command_line_is_taken_and_an_unknown_one_opens_the_list() {
    let (app, _data) = start(&two_models(), Some("Thinker"), None);
    assert_eq!(app.model().map(|model| model.label.as_str()), Some("Thinker"));
    let (mut app, _data) = start(&two_models(), Some("nope"), None);
    assert!(app.model().is_none() && screen(&app).contains("No connected provider serves nope."), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.model().map(|model| model.label.as_str()), Some("Scripted"));
}

#[test]
fn no_model_at_all_says_to_connect_a_provider_and_keeps_what_was_typed() {
    let (mut app, _data) = chat(&FakeEngine::new(Vec::new(), Vec::new()));
    assert!(notices(&app).iter().any(|text| text.starts_with("No provider is connected")));
    send(&mut app, "hello");
    assert_eq!(app.prompt.input.text(), "hello");
}

#[test]
fn only_the_efforts_the_model_takes_are_offered() {
    let engine = two_models();
    let (mut app, _data) = chat(&engine);
    send(&mut app, "/effort");
    assert!(app.overlays.picker.is_none());
    assert!(notices(&app).contains(&"Scripted has no effort levels to choose.".to_owned()));

    send(&mut app, "/model thinker");
    send(&mut app, "/effort max");
    assert!(notices(&app).contains(&"This model takes these efforts: low, high.".to_owned()));
    send(&mut app, "/effort");
    let picker = app.overlays.picker.as_ref().expect("a picker");
    assert_eq!(picker.items.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["low", "high"]);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(screen(&app).contains("high effort"), "{}", screen(&app));
    send(&mut app, "go");
    until(&mut app, |app| !app.busy());
    assert_eq!(engine.requests().last().map(|request| request.session.effort), Some(Effort::High));
}

#[test]
fn clear_starts_another_session_with_the_same_model_and_mode() {
    let engine = two_models();
    let (mut app, _data) = chat(&engine);
    send(&mut app, "/model thinker");
    send(&mut app, "/mode plan");
    send(&mut app, "first");
    until(&mut app, |app| !app.busy());
    send(&mut app, "/clear");
    assert!(app.transcript.entries.is_empty() && app.session.id().is_none());
    send(&mut app, "second");
    until(&mut app, |app| !app.busy());
    let last = engine.requests().pop().expect("a request");
    assert_eq!((last.session.resume, last.session.model.id.as_str()), (None, "far:thinker"));
    assert_eq!(last.policy.permission, app::PermissionMode::Plan);
}

#[test]
fn the_agent_is_listed_and_switched_within_the_session() {
    let engine = two_models();
    let (mut app, data) = chat(&engine);
    let own = data.path().join(brand::DIR).join("agents");
    std::fs::create_dir_all(&own).expect("dir");
    std::fs::write(own.join("mine.md"), "---\nname: mine\ndescription: Mine alone\n---\nYou are mine.").expect("agent");
    send(&mut app, "/agent");
    until(&mut app, |app| app.overlays.picker.is_some());
    type_text(&mut app, "mine alone");
    assert!(screen(&app).contains("❯ mine  Mine alone"), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    until(&mut app, |app| app.session.agent() == Some("mine"));
    send(&mut app, "hello");
    until(&mut app, |app| !app.busy());
    assert_eq!(
        engine.requests().last().and_then(|r| r.session.agent.clone()).map(|agent| agent.name),
        Some("mine".into())
    );
    send(&mut app, "/agent nobody");
    until(&mut app, |app| notices(app).iter().any(|text| text.starts_with("There is no agent called nobody")));
    send(&mut app, "/agent default");
    assert_eq!(app.session.agent(), None);
}
