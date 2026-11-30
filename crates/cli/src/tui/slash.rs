use domain::command::{closest, mistyped_slash, slash_name};

use super::app::App;
use super::commands::{Command, KEYS, stands_for};

fn about(name: &str) -> Option<(&'static str, &'static str)> {
    let alias = Command::ALIASES.into_iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name));
    let name = alias.map_or(name, |(_, of)| stands_for(of));
    Command::HELP.into_iter().find(|(known, _)| known.eq_ignore_ascii_case(name))
}

pub fn help(app: &mut App, name: Option<String>) {
    let Some(name) = name else {
        let mut text = String::from("Commands (/help <command> for one):");
        for (name, about) in Command::HELP {
            text.push_str(&format!("\n  /{name:<10} {about}"));
        }
        let skills = app.catalog.skills().len();
        if skills > 0 {
            text.push_str(&format!("\n  /<skill>    Run one of the {skills} skills; type / to list them"));
        }
        text.push_str(&format!("\n\n{KEYS}"));
        return app.transcript.notice(text);
    };
    let skill = app.catalog.skills().iter().find(|(skill, _)| skill.eq_ignore_ascii_case(&name));
    let text = match (about(&name), skill) {
        (Some((name, about)), _) => format!("/{name}  {about}"),
        (None, Some((skill, about))) => format!("/{skill}  {about}"),
        (None, None) => unknown(app, &name),
    };
    app.transcript.notice(text);
}

pub fn refused(app: &mut App, text: &str) -> bool {
    let notice = match slash_name(text) {
        None => match mistyped_slash(text) {
            None => return false,
            Some("") => "Type a command after the /. /help lists them.".to_owned(),
            Some(typed) => unknown(app, typed),
        },
        Some(name) if Command::known(name) => match about(name) {
            Some((name, about)) => format!("/{name} can't take that. {about}"),
            None => format!("/{name} can't take that. /help lists how each command is used."),
        },
        Some(_) if app.catalog.skills.is_none() => {
            "Still reading the skills of this folder; send it again in a moment.".to_owned()
        }
        Some(name) if app.catalog.skills().iter().any(|(skill, _)| skill == name) => return false,
        Some(name) => unknown(app, name),
    };
    app.prompt.input.set(text);
    app.transcript.notice(notice);
    true
}

fn unknown(app: &App, name: &str) -> String {
    let skills = app.catalog.skills().iter().map(|(skill, _)| skill.as_str());
    let known = Command::HELP.iter().chain(&Command::ALIASES).map(|(name, _)| *name).chain(skills);
    match closest(name, known) {
        Some(near) => format!("/{name} is not a command or skill. Did you mean /{near}?"),
        None => format!("/{name} is not a command or skill. /help lists them."),
    }
}
