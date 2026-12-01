use domain::MainAgentSpec;

use super::app::App;
use super::picker::{Picker, PickerKind};

pub const MAIN: &str = "default";

pub fn listed(app: &App) -> Vec<(String, String)> {
    let main = std::iter::once((MAIN.to_owned(), "The main agent".to_owned()));
    main.chain(app.catalog.agents.iter().cloned()).collect()
}

pub fn open(app: &mut App) {
    let listed = listed(app);
    let current = app.session.agent().unwrap_or(MAIN);
    let cursor = listed.iter().position(|(name, _)| name == current).unwrap_or(0);
    app.overlays.picker = Some(Picker::new(PickerKind::Agent, "Agent", listed, cursor));
}

pub fn choose(app: &mut App, name: &str) {
    if name == MAIN {
        return app.take_agent(None);
    }
    if app.catalog.agents.iter().any(|(known, _)| known == name) {
        return app.take_agent(Some(MainAgentSpec { name: name.to_owned(), definition: None }));
    }
    app.transcript.error(format!("There is no agent called {name}. /agent lists them."));
}
