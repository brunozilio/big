use std::time::{Duration, Instant};

use agent_engine::fake::FakeEngine;
use app::{EngineEvent, PermissionMode};
use domain::conversation::Entry;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::key;
use crate::tui::app::App;
use crate::tui::tests::{engine, finished, send, start, started, type_text, until};

const NONE: KeyModifiers = KeyModifiers::NONE;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const CMD: KeyModifiers = KeyModifiers::SUPER;

struct Desk {
    app: App,
    engine: FakeEngine,
    _data: tempfile::TempDir,
}

fn desk_with(script: Vec<EngineEvent>, delay: Duration) -> Desk {
    let engine = engine(script).with_delay(delay);
    let (app, data) = start(&engine, None, Some(PermissionMode::Ask));
    Desk { app, engine, _data: data }
}

fn desk() -> Desk {
    desk_with(Vec::new(), Duration::ZERO)
}

fn holding(text: &str) -> Desk {
    let mut desk = desk();
    desk.app.prompt.input.set(text);
    desk
}

fn after_sending(prompt: &str) -> Desk {
    let mut desk = desk_with(vec![finished()], Duration::ZERO);
    send(&mut desk.app, prompt);
    until(&mut desk.app, |app| !app.busy());
    desk
}

fn busy() -> Desk {
    let script = vec![started("s"), EngineEvent::TextDelta("slowly".into()), finished()];
    let mut desk = desk_with(script, Duration::from_millis(400));
    send(&mut desk.app, "work");
    desk
}

fn hit(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    key(app, KeyEvent::new(code, modifiers));
}

fn char(app: &mut App, c: char, modifiers: KeyModifiers) {
    hit(app, KeyCode::Char(c), modifiers);
}

fn text(app: &App) -> &str {
    app.prompt.input.text()
}

fn cursor(app: &App) -> usize {
    app.prompt.input.cursor()
}

fn armed(app: &App) -> bool {
    app.prompt.clear_armed.is_some()
}

#[test]
fn left_and_right_move_by_line_with_cmd_and_by_word_with_alt_or_ctrl() {
    let mut app = holding("one two").app;
    hit(&mut app, KeyCode::Left, CMD);
    assert_eq!(cursor(&app), 0);
    hit(&mut app, KeyCode::Right, CMD);
    assert_eq!(cursor(&app), 7);
    hit(&mut app, KeyCode::Left, ALT);
    assert_eq!(cursor(&app), 4);
    hit(&mut app, KeyCode::Left, CTRL);
    assert_eq!(cursor(&app), 0);
    hit(&mut app, KeyCode::Right, ALT);
    assert_eq!(cursor(&app), 3);
    hit(&mut app, KeyCode::Right, CTRL);
    assert_eq!(cursor(&app), 7);
    char(&mut app, 'b', ALT);
    assert_eq!(cursor(&app), 4);
    char(&mut app, 'f', ALT | CTRL);
    assert_eq!(cursor(&app), 7, "alt wins over ctrl");
    hit(&mut app, KeyCode::Left, NONE);
    assert_eq!(cursor(&app), 6);
    hit(&mut app, KeyCode::Right, NONE);
    assert_eq!(cursor(&app), 7);
    hit(&mut app, KeyCode::Home, NONE);
    assert_eq!(cursor(&app), 0);
    hit(&mut app, KeyCode::End, NONE);
    assert_eq!(cursor(&app), 7);
    char(&mut app, 'a', CTRL);
    assert_eq!(cursor(&app), 0);
    char(&mut app, 'e', CTRL);
    assert_eq!(cursor(&app), 7);
    assert_eq!(text(&app), "one two", "nothing was typed");
}

#[test]
fn the_deleting_keys_take_a_character_a_word_or_the_line() {
    let mut app = holding("one two three").app;
    hit(&mut app, KeyCode::Backspace, NONE);
    assert_eq!(text(&app), "one two thre");
    hit(&mut app, KeyCode::Backspace, ALT);
    assert_eq!(text(&app), "one two ");
    char(&mut app, 'w', CTRL);
    assert_eq!(text(&app), "one ");
    hit(&mut app, KeyCode::Backspace, CMD);
    assert_eq!(text(&app), "");

    let mut app = holding("one two three").app;
    hit(&mut app, KeyCode::Home, NONE);
    hit(&mut app, KeyCode::Delete, NONE);
    assert_eq!(text(&app), "ne two three");
    hit(&mut app, KeyCode::Delete, ALT);
    assert_eq!(text(&app), " two three");
    hit(&mut app, KeyCode::Delete, CTRL);
    assert_eq!(text(&app), " three");
    char(&mut app, 'd', ALT);
    assert_eq!(text(&app), "");

    let mut app = holding("gone").app;
    char(&mut app, 'u', CTRL);
    assert_eq!(text(&app), "");
}

#[test]
fn up_and_down_walk_the_suggestions_while_they_are_offered() {
    let mut app = desk().app;
    type_text(&mut app, "/mo");
    let offered = crate::tui::commands::suggestions("mo", app.catalog.skills()).len();
    assert!(offered > 1, "{offered}");
    hit(&mut app, KeyCode::Up, NONE);
    assert_eq!(app.prompt.suggestion, offered - 1, "up from the first wraps to the last");
    hit(&mut app, KeyCode::Down, NONE);
    assert_eq!(app.prompt.suggestion, 0);
    hit(&mut app, KeyCode::Down, NONE);
    assert_eq!(app.prompt.suggestion, 1);
    assert_eq!(text(&app), "/mo", "the prompt is not replaced by history");
    char(&mut app, 'd', NONE);
    assert_eq!(app.prompt.suggestion, 0, "typing goes back to the first");
}

#[test]
fn up_and_down_recall_prompts_at_the_edges_and_move_between_lines_inside() {
    let mut app = after_sending("earlier").app;
    hit(&mut app, KeyCode::Up, NONE);
    assert_eq!(text(&app), "earlier");
    hit(&mut app, KeyCode::Down, NONE);
    assert_eq!(text(&app), "");

    let mut app = after_sending("earlier").app;
    app.prompt.input.set("first\nsecond");
    hit(&mut app, KeyCode::Up, NONE);
    assert_eq!(text(&app), "first\nsecond", "inside the text up moves a line");
    assert!(cursor(&app) <= 5, "{}", cursor(&app));
    hit(&mut app, KeyCode::Down, NONE);
    assert!(cursor(&app) > 5, "{}", cursor(&app));
    assert_eq!(text(&app), "first\nsecond");
    hit(&mut app, KeyCode::Up, NONE);
    hit(&mut app, KeyCode::Up, NONE);
    assert_eq!(text(&app), "earlier", "from the first line up recalls");
}

#[test]
fn enter_sends_and_with_alt_shift_or_as_ctrl_j_breaks_the_line() {
    let mut app = holding("a").app;
    hit(&mut app, KeyCode::Enter, ALT);
    hit(&mut app, KeyCode::Enter, SHIFT);
    char(&mut app, 'j', CTRL);
    assert_eq!(text(&app), "a\n\n\n");
    assert!(app.transcript.entries.is_empty(), "nothing was sent");

    let Desk { mut app, engine, .. } = holding("send me");
    hit(&mut app, KeyCode::Enter, NONE);
    assert!(text(&app).is_empty());
    until(&mut app, |_| !engine.requests().is_empty());
    assert_eq!(engine.requests()[0].prompt.text, "send me");
}

#[test]
fn tab_completes_and_shift_tab_changes_the_mode() {
    let mut app = holding("/mo").app;
    hit(&mut app, KeyCode::Tab, NONE);
    assert_eq!(text(&app), "/model ");

    let mut app = desk().app;
    hit(&mut app, KeyCode::BackTab, NONE);
    assert_eq!(app.mode(), PermissionMode::Ask.next());
}

#[test]
fn esc_interrupts_a_run_before_anything_else() {
    let mut app = busy().app;
    type_text(&mut app, "typed meanwhile");
    hit(&mut app, KeyCode::Esc, NONE);
    assert!(!armed(&app), "the run is interrupted, the prompt is not armed");
    assert_eq!(text(&app), "typed meanwhile");
    until(&mut app, |app| !app.busy());
    assert!(app.transcript.entries.iter().any(|entry| matches!(entry, Entry::Interrupted)));
}

#[test]
fn esc_twice_on_a_typed_prompt_clears_it_however_long_ago_it_was_armed() {
    let mut app = holding("typed").app;
    hit(&mut app, KeyCode::Esc, NONE);
    assert!(armed(&app));
    assert_eq!(text(&app), "typed");
    hit(&mut app, KeyCode::Esc, NONE);
    assert!(!armed(&app) && text(&app).is_empty());

    let mut app = holding("typed").app;
    app.prompt.clear_armed = Some(Instant::now() - Duration::from_secs(60));
    hit(&mut app, KeyCode::Esc, NONE);
    assert!(!armed(&app) && text(&app).is_empty());
}

#[test]
fn any_key_but_esc_disarms() {
    for (code, modifiers) in [(KeyCode::Char('x'), NONE), (KeyCode::Right, NONE), (KeyCode::Char('l'), CTRL)] {
        let mut app = holding("typed").app;
        hit(&mut app, KeyCode::Esc, NONE);
        hit(&mut app, code, modifiers);
        assert!(!armed(&app), "{code:?}");
        hit(&mut app, KeyCode::Esc, NONE);
        assert!(armed(&app) && !text(&app).is_empty(), "{code:?}: the count starts over");
    }
}

#[test]
fn the_control_keys_search_redraw_and_quit() {
    let mut app = desk().app;
    char(&mut app, 'r', CTRL);
    assert!(app.overlays.search.is_some());

    let mut app = desk().app;
    char(&mut app, 'l', CTRL);
    assert!(app.ui.redraw);
    assert!(text(&app).is_empty());

    let mut app = holding("keep").app;
    char(&mut app, 'd', CTRL);
    assert!(!app.ui.quit, "only an empty prompt quits");
    assert_eq!(text(&app), "keep");
    char(&mut app, 'u', CTRL);
    char(&mut app, 'd', CTRL);
    assert!(app.ui.quit);
}

#[test]
fn a_character_is_typed_unless_ctrl_is_held_and_the_page_keys_scroll() {
    let mut app = desk().app;
    char(&mut app, 'a', NONE);
    char(&mut app, 'B', SHIFT);
    char(&mut app, 'c', ALT);
    char(&mut app, 'x', CTRL);
    assert_eq!(text(&app), "aBc");
    hit(&mut app, KeyCode::PageUp, NONE);
    hit(&mut app, KeyCode::PageUp, NONE);
    assert_eq!(app.ui.scroll, 20);
    hit(&mut app, KeyCode::PageDown, NONE);
    assert_eq!(app.ui.scroll, 10);
}
