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
        file: PathBuf,
        #[arg(long, help = "The workflow to run, when the file registers more than one")]
        name: Option<String>,
        #[arg(long, help = "The fixtures file (default: fixtures/<file name>.json)")]
        fixtures: Option<PathBuf>,
        #[arg(long, help = "The item the trigger hands to the workflow, as JSON")]
        item: Option<String>,
    },
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    match args.action {
        Action::Run { file, name, fixtures, item } => {
            let fixtures = fixtures.unwrap_or_else(|| default_fixtures(&file));
            let item = item.unwrap_or_else(|| DEFAULT_ITEM.to_owned());
            execute(&file, name, &fixtures, &item)
        }
    }
}

fn default_fixtures(file: &Path) -> PathBuf {
    let stem = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    PathBuf::from("fixtures").join(format!("{stem}.json"))
}

fn execute(file: &Path, name: Option<String>, fixtures: &Path, item: &str) -> Result<ExitCode, String> {
    let text = std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let workflow = without_sdk_imports(&text);
    let names = content::workflow_run::describe(&workflow)?;
    let chosen = match name {
        Some(name) if names.contains(&name) => name,
        Some(name) => return Err(format!("no workflow named `{name}` in {}; it registers: {names:?}", file.display())),
        None => names.first().cloned().ok_or_else(|| format!("{} registers no workflow", file.display()))?,
    };
    let replies = read_json(fixtures)?;
    let item: Value = serde_json::from_str(item).map_err(|error| format!("--item is not JSON: {error}"))?;
    let outcome = content::workflow_run::run(&workflow, &chosen, &replies, &item)?;
    for step in &outcome.journal {
        println!("{} {} -> {}", step["seq"], step["kind"].as_str().unwrap_or(""), json!(step["ok"]));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({ "workflow": outcome.name, "state": outcome.result["state"], "result": outcome.result["result"] })
        )
        .unwrap_or_default()
    );
    Ok(ExitCode::SUCCESS)
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn without_sdk_imports(text: &str) -> String {
    let package = format!("\"{}\"", crate::sdk::package_name());
    text.lines()
        .filter(|line| !(line.trim_start().starts_with("import ") && line.contains(&package)))
        .collect::<Vec<_>>()
        .join("\n")
}
