use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_engine::fake::FakeEngine;
use app::{Client, EngineEvent, Link, LocalServices, Model, PermissionMode};
use domain::conversation::Entry;
use domain::{SessionId, ToolCall};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tempfile::TempDir;

use super::app::App;
use super::{Start, keys, view};

pub(super) const SETTLES_WITHIN: Duration = Duration::from_secs(120);
pub(super) const SLOW: Duration = Duration::from_millis(60);

pub(super) fn engine(script: Vec<EngineEvent>) -> FakeEngine {
    FakeEngine::new(vec![Model::new("keyed:scripted", "Scripted")], script)
}

pub(super) fn slow(script: Vec<EngineEvent>) -> FakeEngine {
    engine(script).with_delay(SLOW)
}

pub(super) fn client(engine: &FakeEngine) -> Link {
    Client::builder().services(LocalServices::with_engine(Arc::new(engine.clone()))).build().expect("client").link()
}

pub(super) fn start(engine: &FakeEngine, model: Option<&str>, mode: Option<PermissionMode>) -> (App, TempDir) {
    let data = tempfile::tempdir().expect("data");
    let start = Start { cwd: data.path().into(), model: model.map(str::to_owned), mode, agent: None, agents: vec![("mine".into(), "Mine alone".into())], resume: None };
    let mut app = App::new(client(engine), start);
    until(&mut app, |app| !app.catalog.loading && app.catalog.skills.is_some());
    (app, data)
}

pub(super) fn chat(engine: &FakeEngine) -> (App, TempDir) {
    start(engine, None, None)
}

pub(super) fn until(app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + SETTLES_WITHIN;
    while !done(app) {
        assert!(Instant::now() < deadline, "the app never got there in {SETTLES_WITHIN:?}");
        if let Ok(msg) = app.rx.recv_timeout(Duration::from_millis(50)) {
            app.message(msg);
        }
    }
}

pub(super) fn sized(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal.draw(|frame| view::draw(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol().to_owned()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn screen(app: &App) -> String {
    sized(app, 80, 24)
}

pub(super) fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        keys::key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
}

pub(super) fn press(app: &mut App, code: KeyCode) {
    keys::key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

pub(super) fn ctrl(app: &mut App, c: char) {
    keys::key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

pub(super) fn send(app: &mut App, text: &str) {
    type_text(app, text);
    press(app, KeyCode::Enter);
}

pub(super) fn finished() -> EngineEvent {
    EngineEvent::Completed { duration_ms: 1, cost_usd: None }
}

pub(super) fn started(id: &str) -> EngineEvent {
    EngineEvent::SessionStarted(SessionId(id.into()))
}

pub(super) fn prompts(engine: &FakeEngine) -> Vec<String> {
    let requests = engine.requests().into_iter().filter(|request| request.session.command.is_none());
    requests.map(|request| request.prompt.text).collect()
}

pub(super) fn notices(app: &App) -> Vec<String> {
    let said = app.transcript.entries.iter().filter_map(|entry| match entry {
        Entry::Notice(text) | Entry::Passing(text) | Entry::Error(text) => Some(text.clone()),
        _ => None,
    });
    said.collect()
}

#[test]
fn a_prompt_streams_its_reply_and_its_tools() {
    let engine = engine(vec![
        started("s"),
        EngineEvent::ThinkingDelta("I should read main first.".into()),
        EngineEvent::ToolStarted(ToolCall::new("t1", "Read", "src/main.rs")),
        EngineEvent::ToolFinished { id: "t1".into() },
        EngineEvent::TextDelta("All tests pass.".into()),
        EngineEvent::Completed { duration_ms: 5, cost_usd: Some(0.5) },
    ]);
    let (mut app, _data) = chat(&engine);
    assert!(screen(&app).contains("agent · Scripted · auto"), "{}", screen(&app));
    send(&mut app, "run the tests");
    until(&mut app, |app| !app.busy());
    let done = screen(&app);
    for expected in
        ["> run the tests", "✻ Thought", "● Read(src/main.rs)", "● All tests pass.", "✓ Done in 1s", "$0.50"]
    {
        assert!(done.contains(expected), "{expected}: {done}");
    }
    assert!(!done.contains("I should read main first."), "the reasoning is folded: {done}");
    ctrl(&mut app, 'o');
    assert!(screen(&app).contains("I should read main first."), "{}", screen(&app));
}

#[test]
fn shift_tab_and_commands_change_the_chat_without_the_agent() {
    let engine = engine(Vec::new());
    let (mut app, _data) = start(&engine, None, Some(PermissionMode::Ask));
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.mode(), PermissionMode::Plan);
    type_text(&mut app, "/mo");
    assert!(screen(&app).contains("/model") && screen(&app).contains("/mode"), "completions show");
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt.input.text(), "/model ");
    press(&mut app, KeyCode::Enter);
    assert!(screen(&app).contains("❯ Scripted  keyed:scripted"), "the picker opens: {}", screen(&app));
    press(&mut app, KeyCode::Esc);
    send(&mut app, "/help");
    let help = notices(&app).pop().expect("help");
    assert!(help.contains("/model      Pick the model") && help.contains("Ctrl+C on an empty prompt leaves"), "{help}");
    send(&mut app, "/exit");
    assert!(app.ui.quit);
    assert!(engine.requests().is_empty(), "nothing reached the agent");
}

#[test]
fn enter_on_an_unfinished_command_runs_the_one_shown_first() {
    let (mut app, _data) = chat(&engine(Vec::new()));
    send(&mut app, "/mode");
    assert!(screen(&app).contains("Permission mode"), "the exact name wins over /model: {}", screen(&app));
    press(&mut app, KeyCode::Esc);
    send(&mut app, "/mo");
    assert!(screen(&app).contains("❯ Scripted"), "{}", screen(&app));
}

#[test]
fn a_dropped_image_is_attached_to_the_prompt_that_names_it() {
    let engine = engine(vec![finished()]);
    let (mut app, data) = chat(&engine);
    let png = b"\x89PNG\r\n\x1a\n pixels";
    std::fs::write(data.path().join("shot one.png"), png).expect("png");
    type_text(&mut app, "what is");
    keys::paste(&mut app, "'shot one.png'");
    assert_eq!(app.prompt.input.text(), "what is [Image #1] ");
    keys::paste(&mut app, "not a file");
    press(&mut app, KeyCode::Enter);
    until(&mut app, |app| !app.busy() && !engine.requests().is_empty());
    let sent = engine.requests().remove(0);
    assert_eq!(sent.prompt.text, "what is [Image #1] not a file");
    assert_eq!(sent.prompt.images, [domain::Image::from_bytes(png).expect("ok").expect("png")]);
}

#[test]
fn ctrl_o_unfolds_a_long_output_and_the_arguments_of_the_call() {
    let (mut app, _data) = chat(&engine(Vec::new()));
    let long = (1..=8).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let call = ToolCall::new("t", "Bash", "seq 8").with_input(serde_json::json!({ "command": "seq 8", "timeout": 5 }));
    app.transcript.apply(&EngineEvent::ToolStarted(call));
    app.transcript.apply(&EngineEvent::ToolResult { id: "t".into(), output: long, failed: false });
    let folded = screen(&app);
    assert!(folded.contains("+5 lines (ctrl+o to expand)") && !folded.contains("timeout: 5"), "{folded}");
    ctrl(&mut app, 'o');
    let shown = screen(&app);
    assert!(shown.contains("line 8") && !shown.contains("ctrl+o to expand"), "{shown}");
    assert!(shown.contains("command: seq 8") && shown.contains("timeout: 5"), "{shown}");
}

#[test]
fn the_status_line_names_the_agent_the_model_the_mode_the_context_and_the_folder() {
    let model = Model { window: Some(200_000), ..Model::new("keyed:scripted", "Scripted") };
    let (mut app, _data) = chat(&FakeEngine::new(vec![model], Vec::new()));
    app.transcript.context = 50_000;
    app.session.set_agent(Some(domain::MainAgentSpec { name: "explore".into(), definition: None }));
    let shown = sized(&app, 160, 24);
    let status = shown.lines().last().expect("status");
    let folder = super::hints::home_relative(&app.cwd, std::env::home_dir().as_deref());
    assert!(status.contains("explore · Scripted · auto · 75% context left"), "{status}");
    assert!(status.contains(&folder[folder.len() - 12..]), "{status}");
}

#[test]
fn ctrl_c_empties_the_prompt_closes_what_is_open_and_then_leaves() {
    let (mut app, _data) = chat(&engine(Vec::new()));
    type_text(&mut app, "half");
    ctrl(&mut app, 'c');
    assert!(app.prompt.input.is_empty() && !app.ui.quit);
    send(&mut app, "/model");
    ctrl(&mut app, 'c');
    assert!(app.overlays.picker.is_none() && !app.ui.quit);
    ctrl(&mut app, 'c');
    assert!(app.ui.quit);
}
