use ratatui::crossterm::event::KeyCode;

use super::{Action, BINDINGS, Context, Held, Key, first_bound, resolve};

const PLAIN: Held = Held { ctrl: false, alt: false, shift: false, cmd: false };
const CTRL: Held = Held { ctrl: true, ..PLAIN };
const ALT: Held = Held { alt: true, ..PLAIN };
const SHIFT: Held = Held { shift: true, ..PLAIN };
const CMD: Held = Held { cmd: true, ..PLAIN };

const TYPED: Context =
    Context { empty: false, busy: false, completing: false, first_line: true, last_line: true, armed: false };
const EMPTY: Context = Context { empty: true, ..TYPED };

fn every_context() -> Vec<Context> {
    (0u8..64)
        .map(|bits| {
            let bit = |at: u8| bits & (1 << at) != 0;
            Context {
                empty: bit(0),
                busy: bit(1),
                completing: bit(2),
                first_line: bit(3),
                last_line: bit(4),
                armed: bit(5),
            }
        })
        .collect()
}

fn every_held() -> Vec<Held> {
    (0u8..16)
        .map(|bits| Held { ctrl: bits & 1 != 0, alt: bits & 2 != 0, shift: bits & 4 != 0, cmd: bits & 8 != 0 })
        .collect()
}

fn check(cases: &[(&str, Context, KeyCode, Held, Option<Action>)]) {
    for (name, context, code, held, expected) in cases {
        assert_eq!(resolve(context, *code, *held), *expected, "{name}: {code:?} {held:?} in {context:?}");
    }
}

#[test]
fn esc_resolves_by_the_first_of_its_rows_that_holds() {
    let esc = KeyCode::Esc;
    let armed = Context { armed: true, ..TYPED };
    check(&[
        ("a run is interrupted", Context { busy: true, ..EMPTY }, esc, PLAIN, Some(Action::Interrupt)),
        ("a run is interrupted with text typed", Context { busy: true, ..armed }, esc, PLAIN, Some(Action::Interrupt)),
        ("the second esc clears a typed prompt", armed, esc, PLAIN, Some(Action::ClearArmedPrompt)),
        ("the first esc on a typed prompt arms", TYPED, esc, PLAIN, Some(Action::ArmClear)),
        ("an empty prompt has nothing to clear", EMPTY, esc, PLAIN, None),
        ("modifiers do not matter", Context { busy: true, ..TYPED }, esc, CTRL, Some(Action::Interrupt)),
    ]);
}

#[test]
fn left_resolves_by_the_first_of_its_rows_that_holds() {
    let left = KeyCode::Left;
    check(&[
        ("cmd goes to the line start", TYPED, left, CMD, Some(Action::LineStart)),
        ("cmd wins over alt", TYPED, left, Held { alt: true, ..CMD }, Some(Action::LineStart)),
        ("alt moves a word", TYPED, left, ALT, Some(Action::WordLeft)),
        ("ctrl moves a word", TYPED, left, CTRL, Some(Action::WordLeft)),
        ("plain moves a character", TYPED, left, SHIFT, Some(Action::Left)),
    ]);
}

#[test]
fn the_other_keys_resolve_in_each_context_that_changes_them() {
    let completing = Context { completing: true, ..TYPED };
    let inside = Context { first_line: false, last_line: false, ..TYPED };
    let char = KeyCode::Char;
    check(&[
        ("right", TYPED, KeyCode::Right, PLAIN, Some(Action::Right)),
        ("cmd right", TYPED, KeyCode::Right, CMD, Some(Action::LineEnd)),
        ("alt right", TYPED, KeyCode::Right, ALT, Some(Action::WordRight)),
        ("ctrl right", TYPED, KeyCode::Right, CTRL, Some(Action::WordRight)),
        ("backspace", TYPED, KeyCode::Backspace, PLAIN, Some(Action::Backspace)),
        ("backspace on an empty prompt", EMPTY, KeyCode::Backspace, PLAIN, Some(Action::Backspace)),
        ("cmd backspace", TYPED, KeyCode::Backspace, CMD, Some(Action::DeleteToLineStart)),
        ("cmd wins over alt", TYPED, KeyCode::Backspace, Held { alt: true, ..CMD }, Some(Action::DeleteToLineStart)),
        ("alt backspace", TYPED, KeyCode::Backspace, ALT, Some(Action::DeleteWord)),
        ("delete", TYPED, KeyCode::Delete, PLAIN, Some(Action::Delete)),
        ("alt delete", TYPED, KeyCode::Delete, ALT, Some(Action::DeleteWordForward)),
        ("ctrl delete", TYPED, KeyCode::Delete, CTRL, Some(Action::DeleteWordForward)),
        ("up walks the suggestions", completing, KeyCode::Up, PLAIN, Some(Action::SuggestionUp)),
        ("down walks the suggestions", completing, KeyCode::Down, PLAIN, Some(Action::SuggestionDown)),
        ("up recalls from the first line", TYPED, KeyCode::Up, PLAIN, Some(Action::OlderPrompt)),
        ("down recalls from the last line", TYPED, KeyCode::Down, PLAIN, Some(Action::NewerPrompt)),
        ("up moves a line inside the text", inside, KeyCode::Up, PLAIN, Some(Action::LineUp)),
        ("down moves a line inside the text", inside, KeyCode::Down, PLAIN, Some(Action::LineDown)),
        ("enter sends", TYPED, KeyCode::Enter, PLAIN, Some(Action::Submit)),
        ("enter sends while busy", Context { busy: true, ..TYPED }, KeyCode::Enter, PLAIN, Some(Action::Submit)),
        ("alt enter", TYPED, KeyCode::Enter, ALT, Some(Action::NewLine)),
        ("shift enter", TYPED, KeyCode::Enter, SHIFT, Some(Action::NewLine)),
        ("ctrl j", TYPED, char('j'), CTRL, Some(Action::NewLine)),
        ("tab", TYPED, KeyCode::Tab, PLAIN, Some(Action::Complete)),
        ("shift tab", TYPED, KeyCode::BackTab, SHIFT, Some(Action::NextMode)),
        ("home", TYPED, KeyCode::Home, PLAIN, Some(Action::LineStart)),
        ("end", TYPED, KeyCode::End, PLAIN, Some(Action::LineEnd)),
        ("page up", TYPED, KeyCode::PageUp, PLAIN, Some(Action::PageUp)),
        ("page down", TYPED, KeyCode::PageDown, PLAIN, Some(Action::PageDown)),
        ("alt b", TYPED, char('b'), ALT, Some(Action::WordLeft)),
        ("alt f", TYPED, char('f'), ALT, Some(Action::WordRight)),
        ("alt d", TYPED, char('d'), ALT, Some(Action::DeleteWordForward)),
        ("alt d before ctrl d", EMPTY, char('d'), Held { alt: true, ..CTRL }, Some(Action::DeleteWordForward)),
        ("ctrl d quits an empty prompt", EMPTY, char('d'), CTRL, Some(Action::Quit)),
        ("ctrl d does nothing otherwise", TYPED, char('d'), CTRL, None),
        ("ctrl r", TYPED, char('r'), CTRL, Some(Action::SearchHistory)),
        ("ctrl l", TYPED, char('l'), CTRL, Some(Action::Redraw)),
        ("ctrl a", TYPED, char('a'), CTRL, Some(Action::LineStart)),
        ("ctrl e", TYPED, char('e'), CTRL, Some(Action::LineEnd)),
        ("ctrl u", TYPED, char('u'), CTRL, Some(Action::EmptyThePrompt)),
        ("ctrl v", TYPED, char('v'), CTRL, Some(Action::PasteImage)),
        ("ctrl w", TYPED, char('w'), CTRL, Some(Action::DeleteWord)),
        ("a letter is typed", TYPED, char('d'), PLAIN, Some(Action::Insert('d'))),
        ("with shift", TYPED, char('D'), SHIFT, Some(Action::Insert('D'))),
        ("with alt when alt means nothing for it", TYPED, char('x'), ALT, Some(Action::Insert('x'))),
        ("not with ctrl", TYPED, char('x'), CTRL, None),
        ("a key nothing is bound to", TYPED, KeyCode::F(5), PLAIN, None),
    ]);
}

#[test]
fn every_binding_is_the_first_match_somewhere() {
    let (contexts, helds) = (every_context(), every_held());
    for (at, binding) in BINDINGS.iter().enumerate() {
        let code = match binding.key {
            Key::Code(code) => code,
            Key::AnyChar => KeyCode::Char('z'),
        };
        let reached =
            contexts.iter().any(|context| helds.iter().any(|held| first_bound(context, code, *held) == Some(at)));
        assert!(reached, "row {at} is shadowed by the rows above it: {binding:?}");
    }
}

#[test]
fn the_rows_of_one_key_sit_together_in_priority_order() {
    let mut seen: Vec<Key> = Vec::new();
    for binding in BINDINGS {
        if seen.last() == Some(&binding.key) {
            continue;
        }
        assert!(!seen.contains(&binding.key), "{:?} has rows in two places", binding.key);
        seen.push(binding.key);
    }
    assert_eq!(seen.last(), Some(&Key::AnyChar), "typing a character is the last resort");
}
