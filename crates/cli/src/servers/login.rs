use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};

use super::api::Refused;
use super::{Api, Known, address, tokens};

#[derive(Debug, clap::Args)]
pub struct Login {
    #[arg(help = "The server's address, such as https://big.example.com")]
    address: String,
    #[arg(long = "no-open", help = "Only print the address; do not open the browser")]
    no_open: bool,
}

#[derive(Debug, clap::Args)]
pub struct Logout {
    #[arg(help = "The server to leave; the chosen one by default")]
    address: Option<String>,
}

#[derive(Debug, clap::Args)]
pub struct Servers {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    #[command(about = "Use this server from now on, or `local` for this computer")]
    Use {
        #[arg(help = "The server's address, or `local`")]
        address: String,
    },
}

pub fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| error.to_string())
}

pub fn computer() -> String {
    let told = platform::command("hostname").output().map(|output| output.stdout).unwrap_or_default();
    let name = String::from_utf8_lossy(&told);
    let name = name.trim().trim_end_matches(".local");
    if name.is_empty() { brand::COMMAND.to_owned() } else { name.to_owned() }
}

pub fn login(args: &Login, data: &Path) -> Result<ExitCode, String> {
    let url = address(&args.address)?;
    runtime()?.block_on(async {
        let api = Api::at(&url, "", false)?;
        let asked = api.post("/api/auth/device/request", &json!({ "name": computer() })).await;
        let asked = asked.map_err(|refused| not_a_server(&url, refused))?;
        shown(&asked, args.no_open);
        let token = approved(&api, &asked).await?;
        let person = person(&Api::at(&url, &token, false)?).await?;
        tokens::keep(data, &url, &token)?;
        let mut known = Known::read(data);
        known.add(&url, &person);
        known.chosen = Some(url.clone());
        known.write(data)?;
        println!("Signed in to {url} as {person}.");
        Ok(ExitCode::SUCCESS)
    })
}

fn not_a_server(url: &str, refused: Refused) -> String {
    if matches!(refused.status, 404 | 405) {
        return format!("{url} does not take terminals; it may be older than this {}", brand::COMMAND);
    }
    refused.message
}

fn shown(asked: &Value, no_open: bool) {
    let url = asked["url"].as_str().unwrap_or_default();
    println!("Approve this terminal in the browser: {url}");
    println!("The code is {}", asked["code"].as_str().unwrap_or_default());
    if !no_open && (url.starts_with("https://") || url.starts_with("http://")) {
        crate::open_in_browser(url);
    }
}

async fn approved(api: &Api, asked: &Value) -> Result<String, String> {
    let every = Duration::from_secs(asked["every"].as_u64().unwrap_or(3).clamp(1, 30));
    loop {
        tokio::select! {
            () = tokio::time::sleep(every) => {}
            _ = tokio::signal::ctrl_c() => return Err("cancelled".to_owned()),
        }
        match api.post("/api/auth/device", &json!({ "code": asked["device"] })).await {
            Ok(answer) => {
                if let Some(token) = answer["token"].as_str() {
                    return Ok(token.to_owned());
                }
            }
            Err(refused) if refused.status == 0 => {}
            Err(refused) => return Err(refused.message),
        }
    }
}

async fn person(api: &Api) -> Result<String, String> {
    let me = api.get("/api/auth/me").await?;
    let user = &me["user"];
    let named = user["email"].as_str().filter(|email| !email.is_empty()).or_else(|| user["user"].as_str());
    Ok(named.unwrap_or_default().to_owned())
}

pub fn logout(args: &Logout, data: &Path) -> Result<ExitCode, String> {
    let mut known = Known::read(data);
    let named = args.address.clone().or_else(|| known.chosen.clone());
    let named = named.ok_or_else(|| "say which server to leave; `servers` lists them".to_owned())?;
    let url = known.found(&named)?;
    if let Some(token) = tokens::read(data, &url) {
        let api = Api::at(&url, &token, false)?;
        if let Err(refused) = runtime()?.block_on(api.post("/api/auth/logout", &json!({})))
            && refused.status != 401
        {
            eprintln!("{url} could not be told ({refused}); disconnect this computer there too");
        }
    }
    tokens::forget(data, &url)?;
    known.remove(&url);
    known.write(data)?;
    println!("Signed out of {url}.");
    Ok(ExitCode::SUCCESS)
}

pub fn servers(args: &Servers, data: &Path) -> Result<ExitCode, String> {
    let mut known = Known::read(data);
    if let Some(Action::Use { address }) = &args.action {
        known.chosen = if address == super::HERE { None } else { Some(known.found(address)?) };
        known.write(data)?;
    }
    let mark = |chosen: bool| if chosen { "*" } else { " " };
    println!("{} {}", mark(known.chosen.is_none()), super::HERE);
    for server in &known.servers {
        println!("{} {}  {}", mark(known.chosen.as_deref() == Some(&server.url)), server.url, server.person);
    }
    Ok(ExitCode::SUCCESS)
}
