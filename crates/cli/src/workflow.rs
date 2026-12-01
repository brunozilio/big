use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::servers::Where;
use crate::trace::{Style, Trace, short};

const DEFAULT_ITEM: &str = r#"{"id":"i1","title":"exemplo"}"#;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    #[command(
        about = "Run a workflow on this computer: for real, or as a rehearsal answered by a fixtures file (--fixtures)"
    )]
    Run {
        #[arg(help = "The workflow file, or a name read as workflows/<name>.ts or .js")]
        file: PathBuf,
        #[arg(long, help = "The workflow to run, when the file registers more than one")]
        name: Option<String>,
        #[arg(
            long,
            num_args = 0..=1,
            default_missing_value = "",
            help = "Rehearse with the replies of this fixtures file (alone: fixtures/<file name>.json); without it the workflow runs for real"
        )]
        fixtures: Option<String>,
        #[arg(
            long,
            help = "The item the trigger hands to the workflow, as JSON (default: the item of the fixtures file)"
        )]
        item: Option<String>,
        #[arg(short = 'C', long, help = "The folder the real run works in (default: this one)")]
        cwd: Option<PathBuf>,
        #[arg(
            long,
            help = "The model the real run's agents use unless they ask for another, by id or name (see `agent --models`)"
        )]
        model: Option<String>,
    },
}

pub fn run(args: Args, place: &Where, data: &Path) -> Result<ExitCode, String> {
    match args.action {
        Action::Run { file, name, fixtures: Some(fixtures), item, .. } => {
            let file = workflow_file(file);
            let fixtures = if fixtures.is_empty() { default_fixtures(&file) } else { PathBuf::from(fixtures) };
            rehearse(&file, name, &fixtures, item)
        }
        Action::Run { file, name, fixtures: None, item, cwd, model } => {
            let item = parsed_item(item)?;
            let workflow = match name {
                Some(name) => name,
                None => workflow_name(&file),
            };
            crate::live::workflow(crate::live::Run { name: &workflow, item, cwd, model: model.as_deref() }, place, data)
        }
    }
}

fn parsed_item(item: Option<String>) -> Result<Value, String> {
    let text = item.unwrap_or_else(|| DEFAULT_ITEM.to_owned());
    serde_json::from_str(&text).map_err(|error| format!("--item is not JSON: {error}"))
}

fn workflow_name(given: &Path) -> String {
    if given.extension().is_none() && !given.is_file() {
        return given.display().to_string();
    }
    given.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

fn workflow_file(given: PathBuf) -> PathBuf {
    if given.is_file() || given.extension().is_some() {
        return given;
    }
    let named = ["ts", "js"].iter().map(|ext| Path::new("workflows").join(given.with_extension(ext)));
    named.into_iter().find(|file| file.is_file()).unwrap_or(given)
}

fn default_fixtures(file: &Path) -> PathBuf {
    let stem = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    PathBuf::from("fixtures").join(format!("{stem}.json"))
}

fn rehearse(file: &Path, name: Option<String>, fixtures: &Path, item: Option<String>) -> Result<ExitCode, String> {
    let workflow = content::workflow_run::load(file)?;
    let names = content::workflow_run::describe(&workflow)?;
    let replies = read_json(fixtures)?;
    let chosen = match name.or_else(|| content::workflow_run::declared_workflow(&replies)) {
        Some(name) if names.contains(&name) => name,
        Some(name) => return Err(format!("no workflow named `{name}` in {}; it registers: {names:?}", file.display())),
        None => names.first().cloned().ok_or_else(|| format!("{} registers no workflow", file.display()))?,
    };
    let item: Value = match item {
        Some(item) => serde_json::from_str(&item).map_err(|error| format!("--item is not JSON: {error}"))?,
        None => match content::workflow_run::declared_item(&replies) {
            Some(item) => item,
            None => serde_json::from_str(DEFAULT_ITEM).map_err(|error| error.to_string())?,
        },
    };
    let mut trace = Trace::new(std::io::stdout().lock(), Style::Log, std::io::stdout().is_terminal());
    trace.line("", &format!("rehearsing {chosen} with {}", fixtures.display()));
    let outcome = content::workflow_run::run_watched(&workflow, &chosen, &replies, &item, &mut |step, named| {
        trace.line("", &told(step, named));
    })?;
    let ended =
        json!({ "workflow": outcome.name, "state": outcome.result["state"], "result": outcome.result["result"] });
    println!("{}", serde_json::to_string_pretty(&ended).unwrap_or_default());
    Ok(if outcome.result["state"] == "completed" { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn told(step: &Value, named: &str) -> String {
    match step.get("error") {
        Some(error) => format!("#{} {named} -> error {}", step["seq"], short(&error.to_string())),
        None => format!("#{} {named} -> {}", step["seq"], short(&step["ok"].to_string())),
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct Probe {
        #[command(subcommand)]
        action: Action,
    }

    fn fixtures_of(line: &[&str]) -> Option<String> {
        let probe = Probe::try_parse_from(line).expect("parse");
        let Action::Run { fixtures, .. } = probe.action;
        fixtures
    }

    #[test]
    fn without_fixtures_the_run_is_real_and_with_the_flag_alone_it_rehearses_on_the_default_file() {
        assert_eq!(fixtures_of(&["w", "run", "plan"]), None);
        assert_eq!(fixtures_of(&["w", "run", "plan", "--fixtures"]), Some(String::new()));
        assert_eq!(fixtures_of(&["w", "run", "plan", "--fixtures", "f.json"]), Some("f.json".to_owned()));
    }

    #[test]
    fn a_real_run_names_the_workflow_by_its_file() {
        assert_eq!(workflow_name(Path::new("workflows/plan.ts")), "plan");
        assert_eq!(workflow_name(Path::new("plan")), "plan");
    }

    #[test]
    fn a_rehearsed_step_shows_its_reply_or_its_error() {
        assert_eq!(told(&json!({ "seq": 1, "ok": { "text": "x" } }), "agent"), r#"#1 agent -> {"text":"x"}"#);
        assert_eq!(told(&json!({ "seq": 2, "error": "caiu" }), "tracker.issue"), "#2 tracker.issue -> error \"caiu\"");
    }
}
