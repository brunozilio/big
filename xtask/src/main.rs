mod brand;
mod comments;
mod conformance;
mod contracts;
mod crate_graph;
mod dev_terms;
mod environment;
mod git_commands;
mod harness;
mod history;
mod lint;
mod provider_names;
mod published;
mod routes;
mod test_blocks;
mod web;
mod web_mock;

use std::path::PathBuf;

const USAGE: &str = "usage: xtask lint [--update-baseline] | xtask brand | xtask comments <file>… | xtask web | \
                     xtask check-release | xtask web-fixtures | xtask schemas | \
                     xtask conformance [--publish]";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [task] if task == "lint" => lint::run(&root(), false),
        [task] if task == "brand" => brand::run(&root()),
        [task, files @ ..] if task == "comments" => comments::check(files),
        [task, flag] if task == "lint" && flag == "--update-baseline" => lint::run(&root(), true),
        [task] if task == "conformance" => conformance::run(&root(), false),
        [task, flag] if task == "conformance" && flag == "--publish" => conformance::run(&root(), true),
        [task] if task == "web" => web::build(&root()),
        [task] if task == "check-release" => web::check_release(&root()),
        [task] if task == "web-fixtures" => web::fixtures(),
        [task] if task == "schemas" => web::schemas(),
        _ => Err(USAGE.into()),
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
