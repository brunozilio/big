use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use app::here::Here;
use app::{EngineEvent, Model, PermissionMode};

use crate::servers::{self, Api, Known, Where};
use crate::servers::link::{Place, Wanted};
use crate::trace::{Style, Trace};
use crate::tui;

const INTERRUPTED: i32 = 130;
const TERMINATED: u8 = 143;
const HUNG_UP: u8 = 129;
const SETTLES_WITHIN: std::time::Duration = std::time::Duration::from_secs(4);
const LEAVE: [&str; 3] = ["/exit", "/quit", "/sair"];

#[derive(Debug, Default, clap::Args)]
pub struct Args {
    #[arg(help = "What to ask; without it the conversation stays open, full screen on a terminal")]
    prompt: Option<String>,
    #[arg(long, help = "The agent of the content to talk to (agents/<name>); the main agent by default")]
    agent: Option<String>,
    #[arg(long, help = "The model, by id or name, from any connected provider (see --models)")]
    model: Option<String>,
    #[arg(long, help = "List the models the connected providers serve, then leave")]
    models: bool,
    #[arg(long, value_parser = parse_mode, help = "The permission mode: auto or plan")]
    mode: Option<PermissionMode>,
    #[arg(short = 'C', long, help = "The folder the agent works in (default: this one)")]
    cwd: Option<PathBuf>,
    #[arg(long, help = "Work in this computer's folder, with the conversation and the accounts on the server")]
    local: bool,
    #[arg(long, value_name = "ID", help = "Go on with an earlier conversation (see /resume)")]
    resume: Option<String>,
    #[arg(long, help = "The application to work on, by name or id, when the agent runs on a server")]
    application: Option<String>,
}

fn parse_mode(text: &str) -> Result<PermissionMode, String> {
    domain::command::mode_named(text).ok_or_else(|| format!("`{text}` is not auto, ask, read or plan"))
}

pub fn listed(models: &[Model]) -> Vec<String> {
    models.iter().map(|model| format!("{}  {}  ({})", model.id, model.label, model.provider)).collect()
}

pub fn chosen(models: &[Model], wanted: Option<&str>) -> Result<Model, String> {
    match wanted {
        Some(wanted) => models.iter().find(|model| model.is_named(wanted)).cloned().ok_or_else(|| {
            format!("no connected provider serves `{wanted}`; the models are:\n{}", listed(models).join("\n"))
        }),
        None => models.first().cloned().ok_or_else(|| "no provider is connected; connect one in the app first".into()),
    }
}

pub fn run(args: Args, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let runtime = crate::servers::login::runtime()?;
    let api = servers::reach(place, data)?;
    let wanted = wanted(&args, &api)?;
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let here = lent(&args, &api, data, terminal)?;
    let (link, place, line) = servers::link::open(&api, &wanted, here, &runtime)?;
    let ended = if on_screen(&args, terminal) {
        chat(args, link, place, &runtime)
    } else {
        runtime.spawn(async {
            if tokio::signal::ctrl_c().await.is_ok() {
                std::process::exit(INTERRUPTED);
            }
        });
        talk(args, &link, place)
    };
    drop(line);
    runtime.shutdown_background();
    ended
}

fn wanted(args: &Args, api: &Api) -> Result<Wanted, String> {
    if !api.here {
        if args.cwd.is_some() && !args.local {
            return Err("-C is a folder of this computer; with a server, use --local or an application (--application)".to_owned());
        }
        let computer = args.local.then(servers::login::computer);
        return Ok(Wanted { folder: None, application: args.application.clone(), computer });
    }
    if args.local {
        return Err("--local is for a server in the cloud; here the agent already works in this folder".to_owned());
    }
    if args.application.is_some() {
        return Err("--application is for a server; on this computer the agent works in this folder (or -C)".to_owned());
    }
    let folder = folder(args.cwd.clone())?;
    Ok(Wanted { folder: Some(folder.to_string_lossy().into_owned()), application: None, computer: None })
}

fn lent(args: &Args, api: &Api, data: &Path, terminal: bool) -> Result<Option<Here>, String> {
    if !args.local {
        return Ok(None);
    }
    let folder = folder(args.cwd.clone())?;
    let shown = folder.display().to_string();
    if folder.parent().is_none() || std::env::home_dir().is_some_and(|home| home == folder) {
        return Err(format!("{shown} is too much to lend; go to the folder of the project"));
    }
    let mut known = Known::read(data);
    if !known.lends(&api.base, &shown) {
        if !terminal {
            return Err(format!("{shown} was never lent to {}; run this once in a terminal to allow it", api.base));
        }
        println!("The agent on {} will read and change the files of {shown} and run commands there.", api.base);
        println!("In plan and ask mode this computer asks you before anything changes; in auto it does not.");
        let answer = crate::ask::read_line("Lend this folder? [y/N] ").unwrap_or_default();
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes" | "s" | "sim") {
            return Err("nothing was lent".to_owned());
        }
        known.lend(&api.base, &shown);
        known.write(data)?;
    }
    Here::at(&folder).map(Some)
}

fn on_screen(args: &Args, terminal: bool) -> bool {
    terminal && args.prompt.is_none() && !args.models
}

fn chat(args: Args, link: app::Link, place: Place, runtime: &tokio::runtime::Runtime) -> Result<ExitCode, String> {
    let agent = spec(&place, args.agent.as_deref())?;
    let stop = tui::Stop::default();
    let asked = stop.clone();
    runtime.spawn(async move {
        let Some(code) = signalled().await else { return };
        asked.ask(code);
        tokio::time::sleep(SETTLES_WITHIN).await;
        tui::restore();
        std::process::exit(i32::from(code));
    });
    let start =
        tui::Start { cwd: place.folder.into(), model: args.model, mode: args.mode, agent, agents: place.agents, resume: args.resume };
    tui::run(link, start, &stop).map_err(|error| error.to_string())?;
    Ok(stop.asked().map_or(ExitCode::SUCCESS, ExitCode::from))
}

#[cfg(unix)]
async fn signalled() -> Option<u8> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).ok()?;
    let mut hung_up = signal(SignalKind::hangup()).ok()?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => u8::try_from(INTERRUPTED).ok(),
        _ = terminate.recv() => Some(TERMINATED),
        _ = hung_up.recv() => Some(HUNG_UP),
    }
}

#[cfg(not(unix))]
async fn signalled() -> Option<u8> {
    tokio::signal::ctrl_c().await.ok()?;
    u8::try_from(INTERRUPTED).ok()
}

fn folder(cwd: Option<PathBuf>) -> Result<PathBuf, String> {
    let cwd = match cwd {
        Some(dir) => dir,
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    std::fs::canonicalize(&cwd).map_err(|error| format!("{}: {error}", cwd.display()))
}

fn spec(place: &Place, agent: Option<&str>) -> Result<Option<domain::MainAgentSpec>, String> {
    let Some(name) = agent else { return Ok(None) };
    let known = place.agents.iter().any(|(known, _)| known == name);
    let found = known.then(|| domain::MainAgentSpec { name: name.to_owned(), definition: None });
    found.map(Some).ok_or_else(|| format!("there is no agent called {name}"))
}

fn talk(args: Args, client: &app::Link, place: Place) -> Result<ExitCode, String> {
    let models = client.models().map_err(|error| error.to_string())?;
    if args.models {
        listed(&models).iter().for_each(|line| println!("{line}"));
        if models.is_empty() {
            eprintln!("no connected provider listed a model");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let model = chosen(&models, args.model.as_deref())?;
    let spec = spec(&place, args.agent.as_deref())?;
    let label = format!("{} · {}", args.agent.as_deref().unwrap_or("agent"), model.label);
    let mut session = client.session(place.folder, model).agent(spec);
    if let Some(mode) = args.mode {
        session.set_permission(mode);
    }
    let color = std::io::stdout().is_terminal();
    let mut trace = Trace::new(std::io::stdout(), Style::Chat, color);
    if let Some(prompt) = args.prompt {
        return Ok(if turn(&session, &prompt, &mut trace)? { ExitCode::SUCCESS } else { ExitCode::FAILURE });
    }
    trace.line("", &format!("{label} — {} to leave", LEAVE[0]));
    while let Some(prompt) = crate::ask::read_line("\n› ") {
        let prompt = prompt.trim();
        if LEAVE.contains(&prompt) {
            break;
        }
        if !prompt.is_empty() {
            turn(&session, prompt, &mut trace)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn turn<W: std::io::Write>(session: &app::Session, prompt: &str, trace: &mut Trace<W>) -> Result<bool, String> {
    let mut run = session.send(prompt).map_err(|error| error.to_string())?;
    let mut ok = true;
    while let Some(event) = run.next_event() {
        match &event {
            EngineEvent::Asked(ask) => {
                trace.close();
                run.answer(ask.id.clone(), crate::ask::decide(ask)).map_err(|error| error.to_string())?;
            }
            EngineEvent::Failed(_) | EngineEvent::Failure(_) | EngineEvent::Cancelled => {
                ok = false;
                trace.event("", &event);
            }
            _ => trace.event("", &event),
        }
    }
    trace.close();
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, label: &str) -> Model {
        Model::new(id, label).served_by(domain::ModelProvider::new("local"))
    }

    #[test]
    fn the_screen_opens_only_on_a_terminal_without_a_prompt_or_a_listing() {
        assert!(on_screen(&Args::default(), true));
        assert!(!on_screen(&Args::default(), false));
        assert!(!on_screen(&Args { prompt: Some("hi".into()), ..Args::default() }, true));
        assert!(!on_screen(&Args { models: true, ..Args::default() }, true));
    }

    #[test]
    fn a_model_is_chosen_by_id_or_name_and_an_unknown_one_lists_the_others() {
        let models = [model("local:qwen", "Qwen 3"), model("other:big", "Big")];
        assert_eq!(chosen(&models, Some("qwen")).expect("bare id").id, "local:qwen");
        assert_eq!(chosen(&models, Some("Big")).expect("name").id, "other:big");
        assert_eq!(chosen(&models, None).expect("first").id, "local:qwen");
        let error = chosen(&models, Some("nope")).expect_err("unknown");
        assert!(error.contains("local:qwen  Qwen 3  (local)"), "{error}");
        assert!(chosen(&[], None).is_err());
    }
}
