mod deployed;
mod git;
mod installed;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::json;

pub use installed::load;
use installed::{Sdks, Wanted};

const CONTENT: &str = "content";
const ONLY_DEPLOYED: &str = "only a deployment that keeps its packages in a shared storage goes back to an earlier list";
const ENTRY: &str = "sdk/index.js";

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    #[command(about = "Install agents, workflows, connectors or providers from a Git URL, or read a folder live from disk")]
    Install {
        #[arg(help = "A Git URL, cloned with this machine's Git credentials, or a folder, read live from disk")]
        source: String,
        #[arg(long = "ref", help = "The branch, tag or commit of the Git URL (the default branch by default)")]
        reference: Option<String>,
        #[arg(long, help = "The name to install it under (the last part of the source by default)")]
        name: Option<String>,
        #[arg(long, help = "The subfolder that holds the content, when it is not the whole source")]
        path: Option<String>,
    },
    #[command(about = "List the installed SDKs: name, commit, ref, path and source")]
    List,
    #[command(about = "Fetch the installed SDKs again and bring in what changed of commit")]
    Update {
        #[arg(help = "The SDK to update; all of them by default")]
        name: Option<String>,
    },
    #[command(about = "Uninstall an SDK; a folder read live stays where it is")]
    Uninstall { name: String },
    #[command(about = "Put back an earlier list of the packages of a deployment with several servers")]
    Rollback {
        #[arg(help = "The list to go back to; the one before the current by default")]
        to: Option<u64>,
    },
    #[command(about = "Write the workflow SDK into a folder as a local package, to depend on it with `file:`")]
    Package { folder: PathBuf },
    #[command(
        about = "Create a workflow folder: the SDK in node_modules, a package.json, an example workflow and fixtures"
    )]
    Init { folder: PathBuf },
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    let sdks = || crate::data_dir().map(|data| Sdks::at(&data));
    if !matches!(args.action, Action::Package { .. } | Action::Init { .. })
        && let Some(deployment) = server::supply::deployed(&crate::data_dir()?)?
    {
        let told = || deployment.tell();
        return deployed_run(args.action, &deployed::Deployed::on(&deployment.kept, &told));
    }
    match args.action {
        Action::Install { source, reference, name, path } => {
            let (reference, path) = (reference.unwrap_or_default(), path.unwrap_or_default());
            changed(sdks()?.install(&Wanted { source, reference, name, path }))
        }
        Action::List => said(Ok(sdks()?.list())),
        Action::Update { name } => changed(sdks()?.update(name.as_deref())),
        Action::Uninstall { name } => changed(sdks()?.uninstall(&name)),
        Action::Rollback { .. } => Err(ONLY_DEPLOYED.to_owned()),
        Action::Package { folder } => {
            said(package(&folder).map(|name| format!("installed {name} into {}", folder.display())))
        }
        Action::Init { folder } => {
            said(init(&folder).map(|()| format!("created the workflow folder {}", folder.display())))
        }
    }
}

fn deployed_run(action: Action, sdk: &deployed::Deployed<'_>) -> Result<ExitCode, String> {
    said(match action {
        Action::Install { source, reference, name, path } => {
            let (reference, path) = (reference.unwrap_or_default(), path.unwrap_or_default());
            sdk.install(&Wanted { source, reference, name, path })
        }
        Action::List => sdk.list(),
        Action::Update { name } => sdk.update(name.as_deref()),
        Action::Uninstall { name } => sdk.uninstall(&name),
        Action::Rollback { to } => sdk.back(to),
        Action::Package { .. } | Action::Init { .. } => Err("this writes a folder of this machine".to_owned()),
    })
}

fn said(told: Result<String, String>) -> Result<ExitCode, String> {
    println!("{}", told?);
    Ok(ExitCode::SUCCESS)
}

fn changed(told: Result<String, String>) -> Result<ExitCode, String> {
    said(told)?;
    if brand::content::RELOAD_SECONDS.trim().parse().unwrap_or(0_u64) == 0 {
        println!("[content] reload_seconds is off: an app that is open loads this when it starts again");
    }
    Ok(ExitCode::SUCCESS)
}

pub fn package_name() -> String {
    content::package()
}

fn manifest() -> String {
    json!({
        "name": package_name(),
        "version": env!("CARGO_PKG_VERSION"),
        "private": true,
        "type": "module",
        "main": format!("./{CONTENT}/{ENTRY}"),
        "exports": { ".": format!("./{CONTENT}/{ENTRY}") },
        "files": [CONTENT],
    })
    .to_string()
}

pub fn package(folder: &Path) -> Result<String, String> {
    for (part, installed) in [(content::SDK, content::sdk_installed()), (content::CONTENT, content::content_installed())] {
        if !installed {
            return Err(content::missing(part));
        }
    }
    let target = folder.join(CONTENT);
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    write(&folder.join("package.json"), manifest().as_bytes())?;
    for (path, bytes) in content::base_files() {
        write(&target.join(path), &bytes)?;
    }
    Ok(package_name())
}

fn init(folder: &Path) -> Result<(), String> {
    let name = package(&folder.join("node_modules").join(package_name()))?;
    let package =
        json!({ "name": "workflows", "private": true, "type": "module", "dependencies": { name.clone(): "*" } });
    write(&folder.join("package.json"), format!("{package:#}\n").as_bytes())?;
    write(&folder.join("workflows/example.js"), example(&name).as_bytes())?;
    write(&folder.join("fixtures/example.json"), b"{\n  \"notes.add\": { \"id\": \"c1\" }\n}\n")
}

fn example(name: &str) -> String {
    format!(
        "import {{ workflow, on }} from \"{name}\";\n\nworkflow({{\n  name: \"example\",\n  triggers: [on(\"schedule\", {{ cron: \"0 9 * * 1\" }})],\n  async run(ctx, item) {{\n    const plan = await ctx.agent(\"planner\", `planeje ${{item.title}}`);\n    return {{ plan: plan.text }};\n  }},\n}});\n"
    )
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_package_is_named_after_the_company_and_holds_the_sdk_entry() {
        let folder = std::env::temp_dir().join(format!("sdk-package-{}", std::process::id()));
        let name = package(&folder).expect("install");
        assert_eq!(name, package_name());
        assert!(folder.join(CONTENT).join(ENTRY).is_file());
        assert!(folder.join(CONTENT).join(content::declarations::STEPS).join("index.js").is_file());
        assert!(!folder.join(CONTENT).join("sdk/steps").exists());
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("package.json")).expect("manifest"))
                .expect("json");
        assert_eq!(manifest["type"], "module");
        assert_eq!(manifest["name"], package_name());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_new_install_drops_the_files_an_older_one_left() {
        let folder = std::env::temp_dir().join(format!("sdk-reinstall-{}", std::process::id()));
        let stale = folder.join(CONTENT).join("gone.ts");
        write(&stale, b"export const gone = 1;\n").expect("stale");
        package(&folder).expect("install");
        assert!(!stale.exists());
        assert!(folder.join(CONTENT).join(ENTRY).is_file());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
