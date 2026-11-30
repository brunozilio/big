use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::app::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    LineStart,
    LineEnd,
    WordLeft,
    WordRight,
    Left,
    Right,
    DeleteToLineStart,
    DeleteWordForward,
    DeleteWord,
    Backspace,
    Delete,
    EmptyThePrompt,
    SuggestionUp,
    SuggestionDown,
    OlderPrompt,
    NewerPrompt,
    LineUp,
    LineDown,
    NewLine,
    Submit,
    Complete,
    NextMode,
    Interrupt,
    ArmClear,
    ClearArmedPrompt,
    SearchHistory,
    Redraw,
    Quit,
    PasteImage,
    Insert(char),
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Context {
    pub empty: bool,
    pub busy: bool,
    pub completing: bool,
    pub first_line: bool,
    pub last_line: bool,
    pub armed: bool,
}

impl Context {
    pub fn of(app: &App) -> Self {
        let input = &app.prompt.input;
        Self {
            empty: input.is_empty(),
            busy: app.busy(),
            completing: offered(app) > 0,
            first_line: input.on_first_line(),
            last_line: input.on_last_line(),
            armed: app.prompt.clear_armed.is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Always,
    Completing,
    FirstLine,
    LastLine,
    Busy,
    Empty,
    Typed,
    Armed,
}

impl When {
    pub fn holds(self, context: &Context) -> bool {
        match self {
            Self::Always => true,
            Self::Completing => context.completing,
            Self::FirstLine => context.first_line,
            Self::LastLine => context.last_line,
            Self::Busy => context.busy,
            Self::Empty => context.empty,
            Self::Typed => !context.empty,
            Self::Armed => context.armed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

impl Held {
    pub fn of(modifiers: KeyModifiers) -> Self {
        Self {
            ctrl: modifiers.contains(KeyModifiers::CONTROL),
            alt: modifiers.contains(KeyModifiers::ALT),
            shift: modifiers.contains(KeyModifiers::SHIFT),
            cmd: modifiers.intersects(KeyModifiers::SUPER | KeyModifiers::META),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mods {
    Any,
    Ctrl,
    NoCtrl,
    Alt,
    Cmd,
    AltOrCtrl,
    AltOrShift,
}

impl Mods {
    pub fn holds(self, held: Held) -> bool {
        match self {
            Self::Any => true,
            Self::Ctrl => held.ctrl,
            Self::NoCtrl => !held.ctrl,
            Self::Alt => held.alt,
            Self::Cmd => held.cmd,
            Self::AltOrCtrl => held.alt || held.ctrl,
            Self::AltOrShift => held.alt || held.shift,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Code(KeyCode),
    AnyChar,
}

impl Key {
    fn is(self, code: KeyCode) -> bool {
        match self {
            Self::Code(wanted) => wanted == code,
            Self::AnyChar => matches!(code, KeyCode::Char(_)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Do(Action),
    Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub key: Key,
    pub mods: Mods,
    pub when: When,
    pub then: Then,
}

const fn on(code: KeyCode, mods: Mods, when: When, action: Action) -> Binding {
    Binding { key: Key::Code(code), mods, when, then: Then::Do(action) }
}

const fn letter(c: char, mods: Mods, when: When, action: Action) -> Binding {
    on(KeyCode::Char(c), mods, when, action)
}

pub const BINDINGS: &[Binding] = &[
    on(KeyCode::Esc, Mods::Any, When::Busy, Action::Interrupt),
    on(KeyCode::Esc, Mods::Any, When::Armed, Action::ClearArmedPrompt),
    on(KeyCode::Esc, Mods::Any, When::Typed, Action::ArmClear),
    on(KeyCode::Left, Mods::Cmd, When::Always, Action::LineStart),
    on(KeyCode::Left, Mods::AltOrCtrl, When::Always, Action::WordLeft),
    on(KeyCode::Left, Mods::Any, When::Always, Action::Left),
    on(KeyCode::Right, Mods::Cmd, When::Always, Action::LineEnd),
    on(KeyCode::Right, Mods::AltOrCtrl, When::Always, Action::WordRight),
    on(KeyCode::Right, Mods::Any, When::Always, Action::Right),
    on(KeyCode::Backspace, Mods::Cmd, When::Always, Action::DeleteToLineStart),
    on(KeyCode::Backspace, Mods::Alt, When::Always, Action::DeleteWord),
    on(KeyCode::Backspace, Mods::Any, When::Always, Action::Backspace),
    on(KeyCode::Delete, Mods::AltOrCtrl, When::Always, Action::DeleteWordForward),
    on(KeyCode::Delete, Mods::Any, When::Always, Action::Delete),
    on(KeyCode::Up, Mods::Any, When::Completing, Action::SuggestionUp),
    on(KeyCode::Up, Mods::Any, When::FirstLine, Action::OlderPrompt),
    on(KeyCode::Up, Mods::Any, When::Always, Action::LineUp),
    on(KeyCode::Down, Mods::Any, When::Completing, Action::SuggestionDown),
    on(KeyCode::Down, Mods::Any, When::LastLine, Action::NewerPrompt),
    on(KeyCode::Down, Mods::Any, When::Always, Action::LineDown),
    on(KeyCode::Enter, Mods::AltOrShift, When::Always, Action::NewLine),
    on(KeyCode::Enter, Mods::Any, When::Always, Action::Submit),
    on(KeyCode::Tab, Mods::Any, When::Always, Action::Complete),
    on(KeyCode::BackTab, Mods::Any, When::Always, Action::NextMode),
    on(KeyCode::Home, Mods::Any, When::Always, Action::LineStart),
    on(KeyCode::End, Mods::Any, When::Always, Action::LineEnd),
    on(KeyCode::PageUp, Mods::Any, When::Always, Action::PageUp),
    on(KeyCode::PageDown, Mods::Any, When::Always, Action::PageDown),
    letter('b', Mods::Alt, When::Always, Action::WordLeft),
    letter('f', Mods::Alt, When::Always, Action::WordRight),
    letter('d', Mods::Alt, When::Always, Action::DeleteWordForward),
    letter('d', Mods::Ctrl, When::Empty, Action::Quit),
    letter('j', Mods::Ctrl, When::Always, Action::NewLine),
    letter('r', Mods::Ctrl, When::Always, Action::SearchHistory),
    letter('l', Mods::Ctrl, When::Always, Action::Redraw),
    letter('a', Mods::Ctrl, When::Always, Action::LineStart),
    letter('e', Mods::Ctrl, When::Always, Action::LineEnd),
    letter('u', Mods::Ctrl, When::Always, Action::EmptyThePrompt),
    letter('v', Mods::Ctrl, When::Always, Action::PasteImage),
    letter('w', Mods::Ctrl, When::Always, Action::DeleteWord),
    Binding { key: Key::AnyChar, mods: Mods::NoCtrl, when: When::Always, then: Then::Type },
];

pub fn first_bound(context: &Context, code: KeyCode, held: Held) -> Option<usize> {
    BINDINGS.iter().position(|binding| binding.key.is(code) && binding.mods.holds(held) && binding.when.holds(context))
}

pub fn resolve(context: &Context, code: KeyCode, held: Held) -> Option<Action> {
    let bound = BINDINGS.get(first_bound(context, code, held)?)?;
    match (bound.then, code) {
        (Then::Do(action), _) => Some(action),
        (Then::Type, KeyCode::Char(c)) => Some(Action::Insert(c)),
        (Then::Type, _) => None,
    }
}

pub fn edit(app: &mut App, event: KeyEvent) {
    let held = Held::of(event.modifiers);
    if event.code != KeyCode::Esc {
        app.prompt.clear_armed = None;
    }
    if let Some(action) = resolve(&Context::of(app), event.code, held) {
        perform(app, action);
    }
}

pub fn perform(app: &mut App, action: Action) {
    match action {
        Action::LineStart
        | Action::LineEnd
        | Action::WordLeft
        | Action::WordRight
        | Action::Left
        | Action::Right
        | Action::DeleteToLineStart
        | Action::DeleteWordForward
        | Action::DeleteWord
        | Action::Backspace
        | Action::Delete
        | Action::EmptyThePrompt
        | Action::OlderPrompt
        | Action::NewerPrompt
        | Action::LineUp
        | Action::LineDown
        | Action::NewLine
        | Action::Insert(_) => edit_text(app, action),
        Action::SuggestionUp
        | Action::SuggestionDown
        | Action::Complete
        | Action::ArmClear
        | Action::ClearArmedPrompt
        | Action::SearchHistory => change_the_prompt(app, action),
        Action::Submit
        | Action::NextMode
        | Action::Interrupt
        | Action::Redraw
        | Action::Quit
        | Action::PasteImage
        | Action::PageUp
        | Action::PageDown => act(app, action),
    }
}

fn edit_text(app: &mut App, action: Action) {
    let input = &mut app.prompt.input;
    match action {
        Action::LineStart => input.home(),
        Action::LineEnd => input.end(),
        Action::WordLeft => input.word_left(),
        Action::WordRight => input.word_right(),
        Action::Left => input.left(),
        Action::Right => input.right(),
        Action::DeleteToLineStart => input.delete_to_line_start(),
        Action::DeleteWordForward => input.delete_word_forward(),
        Action::DeleteWord => input.delete_word(),
        Action::Backspace => input.backspace(),
        Action::Delete => input.delete(),
        Action::EmptyThePrompt => input.clear(),
        Action::OlderPrompt => input.older(),
        Action::NewerPrompt => input.newer(),
        Action::LineUp => input.line(true),
        Action::LineDown => input.line(false),
        Action::NewLine => input.insert('\n'),
        Action::Insert(c) => {
            input.insert(c);
            app.prompt.suggestion = 0;
        }
        _ => {}
    }
}

fn change_the_prompt(app: &mut App, action: Action) {
    match action {
        Action::SuggestionUp => {
            app.prompt.suggestion = super::commands::step(app.prompt.suggestion, offered(app), false);
        }
        Action::SuggestionDown => {
            app.prompt.suggestion = super::commands::step(app.prompt.suggestion, offered(app), true);
        }
        Action::Complete => complete(app),
        Action::ArmClear => app.prompt.clear_armed = Some(Instant::now()),
        Action::ClearArmedPrompt => {
            app.prompt.input.clear();
            app.prompt.clear_armed = None;
        }
        Action::SearchHistory => {
            let mut found = super::search::Search::default();
            found.find(app.prompt.input.history(), false);
            app.overlays.search = Some(found);
        }
        _ => {}
    }
}

fn act(app: &mut App, action: Action) {
    match action {
        Action::Submit => {
            complete(app);
            app.submit();
        }
        Action::NextMode => app.next_mode(),
        Action::Interrupt => app.cancel(),
        Action::Redraw => app.ui.redraw = true,
        Action::Quit => app.ui.quit = true,
        Action::PasteImage => super::attach::paste_image(app),
        Action::PageUp => app.ui.page_up(),
        Action::PageDown => app.ui.page_down(),
        _ => {}
    }
}

fn offered(app: &App) -> usize {
    app.prompt.input.slash_word().map_or(0, |typed| super::commands::suggestions(typed, app.catalog.skills()).len())
}

fn complete(app: &mut App) {
    let Some(typed) = app.prompt.input.slash_word() else { return };
    let found = super::commands::suggestions(typed, app.catalog.skills());
    if let Some((name, _)) = found.get(app.prompt.suggestion % found.len().max(1)) {
        app.prompt.input.set(&format!("/{name} "));
        app.prompt.suggestion = 0;
    }
}

#[cfg(test)]
#[path = "prompt_keys_tests.rs"]
mod tests;
