use std::io::{Stdout, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event};

use super::app::App;
use super::{background, keys, selection, view};

const FRAME: Duration = Duration::from_millis(80);
const ANIMATING: Duration = Duration::from_millis(33);
pub(super) const BURST: usize = 256;

type Tty = Terminal<CrosstermBackend<Stdout>>;

#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicU8>);

impl Stop {
    pub fn ask(&self, code: u8) {
        self.0.store(code, Ordering::SeqCst);
    }

    pub fn asked(&self) -> Option<u8> {
        Some(self.0.load(Ordering::SeqCst)).filter(|code| *code != 0)
    }
}

pub(super) trait Events {
    fn waiting(&mut self, within: Duration) -> std::io::Result<bool>;
    fn next(&mut self) -> std::io::Result<Event>;
}

struct Keyboard;

impl Events for Keyboard {
    fn waiting(&mut self, within: Duration) -> std::io::Result<bool> {
        event::poll(within)
    }

    fn next(&mut self) -> std::io::Result<Event> {
        event::read()
    }
}

pub(super) fn run(app: &mut App, terminal: &mut Tty, stop: &Stop) -> std::io::Result<()> {
    while !app.ui.quit && stop.asked().is_none() {
        frame(app, terminal)?;
    }
    Ok(())
}

fn frame(app: &mut App, terminal: &mut Tty) -> std::io::Result<()> {
    handle_messages(app);
    background::poll(app);
    draw(app, terminal)?;
    let wait = if app.ui.motion.borrow().animating() { ANIMATING } else { FRAME };
    if Keyboard.waiting(wait)? {
        apply_waiting(app, &mut Keyboard)?;
    }
    if std::mem::take(&mut app.ui.redraw) {
        terminal.clear()?;
    }
    if std::mem::take(&mut app.ui.bell) {
        ring();
    }
    Ok(())
}

fn draw(app: &mut App, terminal: &mut Tty) -> std::io::Result<()> {
    let mut selected = None;
    terminal.draw(|frame| {
        view::draw(frame, app);
        selected = selection::show(frame.buffer_mut(), &app.ui.selection);
    })?;
    selection::copied(app, selected);
    Ok(())
}

fn handle_messages(app: &mut App) {
    while let Ok(msg) = app.rx.try_recv() {
        app.message(msg);
    }
}

fn ring() {
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x07").and_then(|()| out.flush());
}

pub(super) fn apply_waiting(app: &mut App, events: &mut impl Events) -> std::io::Result<usize> {
    let mut applied = 0;
    loop {
        apply(app, events.next()?);
        applied += 1;
        if applied >= BURST || needs_the_loop(app) {
            return Ok(applied);
        }
        handle_messages(app);
        if needs_the_loop(app) || !events.waiting(Duration::ZERO)? {
            return Ok(applied);
        }
    }
}

fn needs_the_loop(app: &App) -> bool {
    app.ui.quit || app.ui.redraw
}

fn apply(app: &mut App, event: Event) {
    match event {
        Event::Key(key) => {
            app.ui.selection.clear();
            keys::key(app, key);
        }
        Event::Paste(text) => keys::paste(app, &text),
        Event::Mouse(mouse) => selection::mouse(app, mouse),
        Event::FocusGained => app.ui.focused = true,
        Event::FocusLost => app.ui.focused = false,
        Event::Resize(..) => {}
    }
}

#[cfg(test)]
#[path = "event_loop_tests.rs"]
mod tests;
