mod agents;
mod app;
mod ask;
mod attach;
mod background;
mod catalog;
mod clipboard;
mod commands;
mod context;
mod diffs;
mod entries;
mod event_loop;
mod highlight;
mod hints;
mod input;
mod keys;
mod markdown;
mod modes;
mod motion;
mod msg;
mod overlays;
mod panel;
mod pastes;
mod picker;
mod plan;
mod prompt_keys;
mod prompt_state;
mod rendered;
mod resuming;
mod search;
mod selection;
mod session_choices;
mod session_lifecycle;
mod session_state;
mod slash;
mod stopwatch;
mod submit;
mod theme;
mod turn;
mod turn_flow;
mod ui_state;
mod view;
mod warming;
mod workers;
mod wrap;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_asks;
#[cfg(test)]
mod tests_events;
#[cfg(test)]
mod tests_model;
#[cfg(test)]
mod tests_plan;
#[cfg(test)]
mod tests_steering;

use std::path::PathBuf;

use ::app::{Link, PermissionMode};

use app::App;
pub use event_loop::Stop;

#[derive(Debug)]
pub struct Start {
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub mode: Option<PermissionMode>,
    pub agent: Option<domain::MainAgentSpec>,
    pub agents: Vec<(String, String)>,
    pub resume: Option<String>,
}

pub fn run(client: Link, start: Start, stop: &Stop) -> std::io::Result<()> {
    let mut app = App::new(client, start);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))?;
    let screen = modes::Modes::enter()?;
    let result = event_loop::run(&mut app, &mut terminal, stop);
    drop(screen);
    app.leave();
    result
}

pub fn restore() {
    modes::restore();
}
