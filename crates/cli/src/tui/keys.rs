use app::PermissionMode;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::app::App;
use super::ask;
use super::picker::PickerKind;

pub fn key(app: &mut App, event: KeyEvent) {
    if event.kind == KeyEventKind::Release {
        return;
    }
    let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && everywhere(app, event.code) {
        return;
    }
    if app.overlays.search.is_some() {
        return search(app, event, ctrl);
    }
    if app.ask.is_some() {
        return answer(app, event, ctrl);
    }
    if app.overlays.picker.is_some() {
        return pick(app, event, ctrl);
    }
    super::prompt_keys::edit(app, event);
}

fn everywhere(app: &mut App, code: KeyCode) -> bool {
    match code {
        KeyCode::Char('c') => app.interrupt(),
        KeyCode::Char('o') => app.ui.expanded = !app.ui.expanded,
        KeyCode::Char('t') => app.ui.show_tasks = !app.ui.show_tasks,
        _ => return false,
    }
    true
}

pub fn paste(app: &mut App, text: &str) {
    if let Some(pending) = &mut app.ask {
        pending.write(text);
    } else if let Some(picker) = &mut app.overlays.picker {
        picker.narrow(text);
    } else {
        super::attach::paste(app, text);
    }
}

fn answer(app: &mut App, event: KeyEvent, ctrl: bool) {
    let key = match event.code {
        KeyCode::Char(c) if !ctrl => ask::Key::Char(c),
        KeyCode::Up => ask::Key::Up,
        KeyCode::Down => ask::Key::Down,
        KeyCode::Enter => ask::Key::Enter,
        KeyCode::Esc => ask::Key::Esc,
        KeyCode::Backspace => ask::Key::Backspace,
        KeyCode::PageUp => return app.ui.page_up(),
        KeyCode::PageDown => return app.ui.page_down(),
        _ => return,
    };
    let decided = app.ask.as_mut().and_then(|pending| pending.key(key));
    if let Some(decision) = decided {
        app.answer(decision);
    }
}

fn pick(app: &mut App, event: KeyEvent, ctrl: bool) {
    let Some(picker) = &mut app.overlays.picker else { return };
    match event.code {
        KeyCode::Up => picker.up(),
        KeyCode::Down => picker.down(),
        KeyCode::Esc => app.overlays.picker = None,
        KeyCode::Backspace => picker.widen(),
        KeyCode::Char(c) if !ctrl => picker.narrow(c.encode_utf8(&mut [0; 4])),
        KeyCode::Enter => {
            let (kind, picked) = (picker.kind, picker.picked());
            if let Some(at) = picked {
                app.overlays.picker = None;
                take(app, kind, at);
            }
        }
        _ => {}
    }
}

fn take(app: &mut App, kind: PickerKind, at: usize) {
    match kind {
        PickerKind::Model => {
            if let Some(model) = app.catalog.models.get(at).cloned() {
                app.set_model(model);
            }
        }
        PickerKind::Effort => {
            if let Some(effort) = app.session.efforts().get(at) {
                app.set_effort(*effort);
            }
        }
        PickerKind::Mode => {
            if let Some(mode) = PermissionMode::ALL.get(at) {
                app.switch_mode(*mode);
            }
        }
        PickerKind::Conversation => super::resuming::choose(app, at),
        PickerKind::Agent => {
            if let Some((name, _)) = super::agents::listed(app).get(at).cloned() {
                super::agents::choose(app, &name);
            }
        }
    }
}

fn search(app: &mut App, event: KeyEvent, ctrl: bool) {
    let Some(search) = &mut app.overlays.search else { return };
    let history = app.prompt.input.history();
    match event.code {
        KeyCode::Char('r') if ctrl => search.find(history, true),
        KeyCode::Char('g') if ctrl => app.overlays.search = None,
        KeyCode::Char(c) if !ctrl => {
            search.query.push(c);
            search.find(history, false);
        }
        KeyCode::Backspace => {
            search.query.pop();
            search.find(history, false);
        }
        KeyCode::Enter | KeyCode::Tab | KeyCode::Right => {
            let found = search.shown(history).map(str::to_owned);
            app.overlays.search = None;
            if let Some(found) = found {
                app.prompt.input.set(&found);
            }
        }
        KeyCode::Esc => app.overlays.search = None,
        _ => {}
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
