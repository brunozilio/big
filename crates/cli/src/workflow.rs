use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

const DEFAULT_ITEM: &str = r#"{"id":"i1","title":"exemplo","issue":"T-1"}"#;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    #[command(about = "Run a workflow file locally, with its connector replies taken from a fixtures file")]
    Run {
        #[arg(help = "The workflow file, or a name read as workflows/<name>.ts or .js")]
        file: PathBuf,
        #[arg(long, help = "The workflow to run, when the file registers more than one")]
        name: Option<String>,
        #[arg(long, help = "The fixtures file (default: fixtures/<file name>.json)")]
        fixtures: Option<PathBuf>,
        #[arg(
            long,
            help = "The item the trigger hands to the workflow, as JSON (default: the item of the fixtures file)"
        )]
        item: Option<String>,
    },
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    match args.action {
        Action::Run { file, name, fixtures, item } => {
            let file = workflow_file(file);
            let fixtures = fixtures.unwrap_or_else(|| default_fixtures(&file));
            execute(&file, name, &fixtures, item)
        }
    }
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

fn execute(file: &Path, name: Option<String>, fixtures: &Path, item: Option<String>) -> Result<ExitCode, String> {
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
    let outcome = content::workflow_run::run(&workflow, &chosen, &replies, &item)?;
    for (step, named) in outcome.journal.iter().zip(&outcome.answered) {
        match step.get("error") {
            Some(error) => println!("{} {named} -> error {error}", step["seq"]),
            None => println!("{} {named} -> {}", step["seq"], step["ok"]),
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({ "workflow": outcome.name, "state": outcome.result["state"], "result": outcome.result["result"] })
        )
        .unwrap_or_default()
    );
    Ok(if outcome.result["state"] == "completed" { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}
