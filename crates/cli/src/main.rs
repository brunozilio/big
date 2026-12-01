mod agent;
mod ask;
mod discovered;
mod git_credential;
mod http;
mod instance;
mod lease;
mod listings;
mod live;
mod remote;
mod seen;
mod servers;
mod logging;
mod mcp;
mod runner;
mod sdk;
mod teammate;
mod trace;
mod tui;
mod workflow;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

use instance::Instance;

#[derive(Debug, Parser)]
#[command(name = brand::COMMAND, version, about = concat!("Start ", brand::name!(), " on this computer and open it in the browser."))]
struct Cli {
    #[arg(long, help = "The port to listen on (the one in config.toml by default)")]
    port: Option<u16>,
    #[arg(long = "no-open", help = "Only print the address; do not open the browser")]
    no_open: bool,
    #[arg(long = "until-idle", hide = true)]
    until_idle: bool,
    #[command(flatten)]
    place: servers::Where,
    #[command(subcommand)]
    command: Option<Internal>,
}

#[derive(Debug, Subcommand)]
enum Internal {
    #[command(hide = true, about = "Run as a teammate of a lead's team (started by the lead)")]
    Teammate(teammate::Args),
    #[command(name = server::LEASE_FETCH_COMMAND, hide = true, about = "Print what a connection's lease answers to an agent")]
    Lease(lease::Args),
    #[command(name = server::GIT_CREDENTIAL_COMMAND, hide = true, about = "Answer git with an agent's repository credentials")]
    GitCredential(git_credential::Args),
    #[command(
        name = brand::mcp_server::COMMAND.get(),
        about = "Serve the MCP resources the content declares (browser, memory, connectors…) on stdin/stdout, for another agent to use"
    )]
    Mcp(mcp::Args),
    #[command(about = "Install, update, list and uninstall content on this computer, or package the workflow SDK")]
    Sdk(sdk::Args),
    #[command(about = "Run a workflow on this computer, for real or rehearsed with fixtures, showing its trace as it goes")]
    Workflow(workflow::Args),
    #[command(about = "Talk to an agent in the terminal with any connected model, showing its trace as it goes")]
    Agent(agent::Args),
    #[command(about = "Sign in to a server in the cloud; the commands use it from then on")]
    Login(servers::login::Login),
    #[command(about = "Sign out of a server")]
    Logout(servers::login::Logout),
    #[command(about = "List the connected accounts, and connect or disconnect one")]
    Connectors(listings::Connectors),
    #[command(about = "List the AI accounts and how much of each is used")]
    Accounts(listings::Listing),
    #[command(about = "List the models the connected providers serve")]
    Models(listings::Listing),
    #[command(about = "List the applications")]
    Applications(listings::Listing),
    #[command(about = "List your items, and cancel or run one again")]
    Items(listings::Items),
    #[command(about = "Show what was spent")]
    Usage(listings::Usage),
    #[command(about = "List the servers you signed in to, and choose the one the commands use")]
    Servers(servers::login::Servers),
    #[command(
        hide = true,
        about = "Sign the browser logic with a key file and write the signature and public key to a folder"
    )]
    SignLogic { key: PathBuf, out: PathBuf },
}

fn main() -> ExitCode {
    let root = std::env::current_dir().unwrap_or_default();
    if let Err(error) = content::config::texts().map(|texts| brand::live::load(&texts)) {
        eprintln!("{brand_command}: {error}", brand_command = brand::COMMAND);
    }
    if let Ok(data) = data_dir() {
        sdk::load(&data);
    }
    let found = discovered::discover(&discovered::roots(brand::commands::DIRS.get(), &root));
    let matches = discovered::injected(Cli::command(), &found).get_matches();
    if let Some((command, given)) = discovered::chosen(&found, &matches) {
        let args = given.get_many::<OsString>(discovered::ARGS).map(|args| args.cloned().collect()).unwrap_or_default();
        if command.page {
            logging::install(false, false);
            return finish(runner::run(command, args, &root));
        }
        return finish(discovered::run(command, args, &root));
    }
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    let serving = cli.command.is_none();
    logging::install(serving, serving);
    finish(launched(cli, &root))
}

fn launched(cli: Cli, root: &Path) -> Result<ExitCode, String> {
    let place = cli.place.clone();
    match cli.command {
        Some(Internal::Connectors(args)) => data_dir().and_then(|data| listings::connectors(&args, &place, &data)),
        Some(Internal::Accounts(args)) => listed(listings::Kind::Accounts, &args, &place),
        Some(Internal::Models(args)) => listed(listings::Kind::Models, &args, &place),
        Some(Internal::Applications(args)) => listed(listings::Kind::Applications, &args, &place),
        Some(Internal::Items(args)) => data_dir().and_then(|data| listings::item_list(&args, &place, &data)),
        Some(Internal::Usage(args)) => data_dir().and_then(|data| listings::usage_report(&args, &place, &data)),
        Some(Internal::Teammate(args)) => teammate::run(args),
        Some(Internal::Lease(args)) => lease::run(args),
        Some(Internal::GitCredential(args)) => git_credential::run(args),
        Some(Internal::Mcp(args)) => data_dir().and_then(|data| mcp::run(args, data)),
        Some(Internal::Sdk(args)) => sdk::run(args),
        Some(Internal::Workflow(args)) => data_dir().and_then(|data| workflow::run(args, &place, &data)),
        Some(Internal::Agent(args)) => data_dir().and_then(|data| agent::run(args, &place, &data)),
        Some(Internal::Login(args)) => data_dir().and_then(|data| servers::login::login(&args, &data)),
        Some(Internal::Logout(args)) => data_dir().and_then(|data| servers::login::logout(&args, &data)),
        Some(Internal::Servers(args)) => data_dir().and_then(|data| servers::login::servers(&args, &data)),
        Some(Internal::SignLogic { key, out }) => signed_logic(&key, &out),
        None => {
            let port = cli.port.unwrap_or_else(configured_port);
            serve(root, &Serving { port, open: !cli.no_open && configured_open(), until_idle: cli.until_idle })
        }
    }
}

fn listed(kind: listings::Kind, args: &listings::Listing, place: &servers::Where) -> Result<ExitCode, String> {
    data_dir().and_then(|data| listings::listed(kind, args, place, &data))
}

fn signed_logic(key: &Path, out: &Path) -> Result<ExitCode, String> {
    let text = std::fs::read_to_string(key).map_err(|error| format!("{}: {error}", key.display()))?;
    let signed = server::browser_logic::signature_of(&text)?;
    std::fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    for (name, value) in [("logic.sig", &signed.signature), ("logic.key", &signed.key)] {
        let path = out.join(name);
        std::fs::write(&path, value).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn finish(ended: Result<ExitCode, String>) -> ExitCode {
    match ended {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{brand_command}: {message}", brand_command = brand::COMMAND);
            ExitCode::FAILURE
        }
    }
}

fn configured_port() -> u16 {
    brand::server::PORT.trim().parse().unwrap_or(0)
}

fn configured_open() -> bool {
    brand::server::OPEN_BROWSER.trim() != "false"
}

fn data_dir() -> Result<PathBuf, String> {
    platform::data_dir(brand::NAME, brand::COMMAND).ok_or_else(|| "this user has no data folder".to_owned())
}

struct Serving {
    port: u16,
    open: bool,
    until_idle: bool,
}

fn serve(cwd: &Path, asked: &Serving) -> Result<ExitCode, String> {
    let (port, open) = (asked.port, asked.open);
    let repo = std::fs::canonicalize(cwd).map_err(|error| format!("{}: {error}", cwd.display()))?;
    let data = data_dir()?;
    let held = if !instance_lock() {
        None
    } else {
        match instance::claim(&data).map_err(|error| format!("{}: {error}", data.display()))? {
            Instance::Ours(held) => Some(held),
            Instance::Running(url) => return Ok(already_running(url, open)),
        }
    };
    let listener = server::bind(port).map_err(|error| format!("could not listen on 127.0.0.1: {error}"))?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    let url = format!("http://{address}/");
    server::cli_token(&data).map_err(|error| format!("{}: {error}", data.display()))?;
    if let Some(held) = &held {
        held.announce(&url).map_err(|error| error.to_string())?;
    }
    let runtime =
        tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| error.to_string())?;
    println!("{} is running at {url}", brand::NAME);
    if open {
        open_in_browser(&url);
    }
    let launch = server::Launch { repo, data, listener, until_idle: asked.until_idle };
    let stop = stopped();
    let served = runtime.block_on(server::run(launch, stop));
    app::stop_provider_processes();
    served?;
    drop(held);
    Ok(ExitCode::SUCCESS)
}

fn instance_lock() -> bool {
    brand::server::INSTANCE_LOCK.trim().eq_ignore_ascii_case("true")
}

async fn stopped() {
    #[cfg(unix)]
    {
        let Ok(mut terminate) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn already_running(url: Option<String>, open: bool) -> ExitCode {
    match url {
        Some(url) => {
            println!("{} is already running at {url}", brand::NAME);
            if open {
                open_in_browser(&url);
            }
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("{} is already running on this computer, but its address is not known yet.", brand::NAME);
            ExitCode::FAILURE
        }
    }
}

pub fn open_in_browser(url: &str) {
    let mut command = platform::open_url(url);
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(error) => tracing::warn!(%error, "the browser could not be opened"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

    use clap::Parser;

    use super::*;

    #[test]
    fn the_launcher_takes_only_a_port_and_whether_to_open_the_browser() {
        let cli = Cli::parse_from([brand::COMMAND, "--port", "4321", "--no-open"]);
        assert_eq!((cli.port, cli.no_open), (Some(4321), true));
        assert!(cli.command.is_none());
        let plain = Cli::parse_from([brand::COMMAND]);
        assert_eq!((plain.port, plain.no_open), (None, false));
        assert!(Cli::try_parse_from([brand::COMMAND, "--print", "hi"]).is_err());
        for gone in ["link", "reload"] {
            assert!(Cli::try_parse_from([brand::COMMAND, gone]).is_err(), "{gone}");
        }
    }

    #[test]
    fn the_lease_command_takes_the_address_it_asks() {
        let cli = Cli::parse_from([brand::COMMAND, server::LEASE_FETCH_COMMAND, "http://127.0.0.1:1/x"]);
        assert!(matches!(cli.command, Some(Internal::Lease(_))));
    }

    #[test]
    fn the_sdk_command_has_the_verbs_and_options_of_the_cloud_one() {
        let parsed = |words: &[&str]| Cli::try_parse_from([&[brand::COMMAND, "sdk"], words].concat()).is_ok();
        assert!(parsed(&["install", "https://h/x.git", "--ref", "main", "--name", "x", "--path", "sub"]));
        assert!(parsed(&["list"]) && parsed(&["update"]) && parsed(&["update", "x"]) && parsed(&["uninstall", "x"]));
        assert!(parsed(&["package", "node_modules/x"]) && parsed(&["init", "flow"]));
        assert!(!parsed(&["install"]) && !parsed(&["uninstall"]) && !parsed(&["install", "--upload-pack=x"]));
    }

    #[test]
    fn the_mcp_command_takes_the_resources_to_serve() {
        let cli = Cli::parse_from([brand::COMMAND, brand::mcp_server::COMMAND.get(), "memory", "browser", "--project", "/repo"]);
        assert!(matches!(cli.command, Some(Internal::Mcp(_))));
        assert!(Cli::try_parse_from([brand::COMMAND, brand::mcp_server::COMMAND.get()]).is_err());
    }

    #[test]
    fn a_discovered_command_joins_the_launcher_and_keeps_its_arguments() {
        let found = vec![discovered::Discovered {
            group: None,
            name: "ship-it".into(),
            about: "Ship".into(),
            run: vec!["true".into()],
            folder: PathBuf::from("."),
            page: false,
        }];
        let cli = discovered::injected(Cli::command(), &found);
        let matches = cli.try_get_matches_from([brand::COMMAND, "ship-it", "--dry", "x"]).expect("parsed");
        let (name, given) = matches.subcommand().expect("subcommand");
        let args: Vec<&OsString> = given.get_many::<OsString>(discovered::ARGS).expect("args").collect();
        assert_eq!((name, args.len()), ("ship-it", 2));
        let clash = vec![discovered::Discovered { name: server::GIT_CREDENTIAL_COMMAND.into(), ..found[0].clone() }];
        let kept = discovered::injected(Cli::command(), &clash);
        assert_eq!(kept.get_subcommands().count(), Cli::command().get_subcommands().count());
    }

    #[test]
    fn the_defaults_come_from_the_configuration() {
        assert_eq!(configured_port().to_string(), brand::server::PORT.trim());
        assert_eq!(configured_open(), brand::server::OPEN_BROWSER.trim() != "false");
    }
}
