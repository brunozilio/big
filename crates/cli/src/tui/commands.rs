use domain::command::{level_named, mode_named};

use super::app::App;

pub const KEYS: &str = "Keys: Enter sends (and steers while the agent works) · Alt+Enter or Ctrl+J new line · \
                    Esc or Ctrl+C interrupts · Esc Esc clears the prompt · Shift+Tab mode · \
                    Ctrl+R searches past prompts · Ctrl+V pastes an image (or drop a file) · \
                    Ctrl+O expands output, arguments and reasoning · Ctrl+T tasks · Ctrl+L redraws · \
                    PgUp/PgDn or the wheel scroll · drag copies · Ctrl+C on an empty prompt leaves";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help(Option<String>),
    Clear,
    Resume(Option<String>),
    Model(Option<String>),
    Effort(Option<app::Effort>),
    Mode(Option<app::PermissionMode>),
    Agent(Option<String>),
    Compact(String),
    Context,
    Exit,
}

impl Command {
    pub const HELP: [(&'static str, &'static str); 10] = [
        ("help", "Show the commands and keys"),
        ("model", "Pick the model, or /model <id>; it applies from the next message and keeps the conversation"),
        ("effort", "Pick how much the model reasons, or /effort <level>"),
        ("mode", "Pick the permission mode: auto, ask or plan"),
        ("agent", "Pick the agent to talk to, or /agent <name>; /agent default goes back to the main one"),
        ("resume", "Pick an earlier conversation to go on with, or /resume <id>"),
        ("clear", "Clear the conversation and start fresh"),
        ("compact", "Summarize the conversation to free context, /compact <what to keep>"),
        ("context", "Show what fills the context window and what is left"),
        ("exit", "Quit"),
    ];

    pub const ALIASES: [(&'static str, &'static str); 9] = [
        ("new", "clear"),
        ("sessions", "resume"),
        ("reset", "clear"),
        ("models", "model"),
        ("agents", "agent"),
        ("plan", "mode plan"),
        ("quit", "exit"),
        ("sair", "exit"),
        ("?", "help"),
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().strip_prefix('/')?;
        let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let rest = rest.trim();
        let argument = (!rest.is_empty()).then(|| rest.to_owned());
        let bare = |command: Self| argument.is_none().then_some(command);
        match name.to_ascii_lowercase().as_str() {
            "help" | "?" => Some(Self::Help(argument.map(|name| name.trim_start_matches('/').to_owned()))),
            "clear" | "new" | "reset" => bare(Self::Clear),
            "resume" | "sessions" => Some(Self::Resume(argument)),
            "model" | "models" => Some(Self::Model(argument)),
            "plan" => bare(Self::Mode(Some(app::PermissionMode::Plan))),
            "mode" => chosen(argument.as_deref(), mode_named).map(Self::Mode),
            "effort" => chosen(argument.as_deref(), level_named).map(Self::Effort),
            "agent" | "agents" => Some(Self::Agent(argument)),
            "compact" => Some(Self::Compact(argument.unwrap_or_default())),
            "context" => bare(Self::Context),
            "exit" | "quit" | "sair" => bare(Self::Exit),
            _ => None,
        }
    }

    pub fn known(name: &str) -> bool {
        let named = |known: &str| known.eq_ignore_ascii_case(name);
        Self::HELP.iter().any(|(known, _)| named(known)) || Self::ALIASES.iter().any(|(known, _)| named(known))
    }
}

fn chosen<T>(argument: Option<&str>, named: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
    match argument {
        None => Some(None),
        Some(argument) => named(argument).map(Some),
    }
}

pub fn run(app: &mut App, command: Command) {
    match command {
        Command::Help(name) => super::slash::help(app, name),
        Command::Clear => app.new_session(),
        Command::Resume(None) => super::resuming::open(app),
        Command::Resume(Some(id)) => super::resuming::begin(app, &id),
        Command::Model(None) => app.model_picker(),
        Command::Model(Some(wanted)) => app.set_model_named(&wanted),
        Command::Mode(None) => app.mode_picker(),
        Command::Mode(Some(mode)) => app.switch_mode(mode),
        Command::Effort(None) => app.effort_picker(),
        Command::Effort(Some(effort)) => app.set_effort(effort),
        Command::Agent(None) => super::agents::open(app),
        Command::Agent(Some(name)) => super::agents::choose(app, &name),
        Command::Compact(focus) => app.compact(&focus),
        Command::Context => super::context::measure(app),
        Command::Exit => app.ui.quit = true,
    }
}

pub fn stands_for(alias: &str) -> &str {
    alias.split(' ').next().unwrap_or_default()
}

pub fn suggestions(typed: &str, skills: &[(String, String)]) -> Vec<(String, String)> {
    let typed = typed.to_lowercase();
    let builtin = Command::HELP.into_iter().flat_map(|(name, about)| {
        let aliases = Command::ALIASES.into_iter().filter(move |(_, of)| stands_for(of) == name);
        std::iter::once((name.to_owned(), about.to_owned()))
            .chain(aliases.map(move |(alias, of)| (alias.to_owned(), format!("{SAME}{of}: {about}"))))
    });
    let skills = skills.iter().filter(|(name, _)| !Command::known(name)).cloned();
    let wanted = |(name, about): &(String, String)| match typed.is_empty() {
        true => !about.starts_with(SAME),
        false => name.to_lowercase().starts_with(&typed),
    };
    let mut found: Vec<(String, String)> = builtin.chain(skills).filter(wanted).collect();
    if !typed.is_empty() {
        found.sort_by_key(|(name, about)| (*name != typed, about.starts_with(SAME)));
    }
    found
}

const SAME: &str = "Same as /";

pub const SHOWN: usize = 8;

pub fn step(current: usize, len: usize, forward: bool) -> usize {
    match len {
        0 => 0,
        _ if forward => (current % len + 1) % len,
        _ => (current % len + len - 1) % len,
    }
}

pub fn shown(len: usize, chosen: usize) -> std::ops::Range<usize> {
    let start = (chosen + 1).saturating_sub(SHOWN);
    start..(start + SHOWN).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_offer_commands_then_skills_by_prefix() {
        let skills = [("memo".to_owned(), "Writes a memo".to_owned()), ("audit".to_owned(), "Audits".to_owned())];
        let names =
            |typed: &str| -> Vec<String> { suggestions(typed, &skills).into_iter().map(|(name, _)| name).collect() };
        assert_eq!(names("mo"), ["model", "mode", "models"]);
        assert_eq!(names("mode")[0], "mode", "the exact name first");
        assert_eq!(names("me"), ["memo"]);
        assert_eq!(names("ne"), ["new"], "an alias shows too");
        assert_eq!(names("zz"), Vec::<String>::new());
        assert_eq!(names("").len(), Command::HELP.len() + skills.len(), "every one, without the aliases");
    }

    #[test]
    fn every_listed_command_and_alias_is_understood() {
        for (name, _) in Command::HELP.into_iter().chain(Command::ALIASES) {
            assert!(Command::parse(&format!("/{name}")).is_some(), "/{name}");
        }
        assert_eq!(Command::parse("/MODE plan"), Some(Command::Mode(Some(app::PermissionMode::Plan))));
        assert_eq!(Command::parse("/mode sideways"), None);
        assert_eq!(Command::parse("/effort high"), Some(Command::Effort(Some(app::Effort::High))));
        assert_eq!(Command::parse("/exit now"), None);
        assert_eq!(Command::parse("model"), None);
    }

    #[test]
    fn the_window_of_suggestions_follows_the_chosen_one_and_the_steps_wrap() {
        assert_eq!(shown(3, 0), 0..3);
        assert_eq!(shown(20, 10), 3..11);
        assert_eq!((step(0, 3, false), step(2, 3, true), step(0, 0, true)), (2, 0, 0));
    }
}
