use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;

use crate::servers::{self, Api, Where, login};

const AI: &str = "ai:";
const SETTINGS: &str = "/settings/connections";

#[derive(Debug, clap::Args)]
pub struct Listing {
    #[arg(long, global = true, help = "Print what the server answered, as JSON")]
    json: bool,
}

#[derive(Debug, clap::Args)]
pub struct Connectors {
    #[command(flatten)]
    listing: Listing,
    #[command(subcommand)]
    action: Option<ConnectorAction>,
}

#[derive(Debug, clap::Subcommand)]
enum ConnectorAction {
    #[command(about = "List the connectors you can connect")]
    Available,
    #[command(about = "Open the screen where you connect one")]
    Connect,
    #[command(about = "Disconnect an account by its id")]
    Disconnect { id: String },
}

#[derive(Debug, clap::Args)]
pub struct Items {
    #[command(flatten)]
    listing: Listing,
    #[arg(long, help = "Only the items of this application, by name or id")]
    application: Option<String>,
    #[command(subcommand)]
    action: Option<ItemAction>,
}

#[derive(Debug, clap::Subcommand)]
enum ItemAction {
    #[command(about = "Cancel an item")]
    Cancel { id: String },
    #[command(about = "Run an item again")]
    Rerun { id: String },
}

#[derive(Debug, clap::Args)]
pub struct Usage {
    #[command(flatten)]
    listing: Listing,
    #[arg(long, default_value_t = 30, value_parser = days, help = "The last 7, 30 or 90 days")]
    days: u32,
}

fn days(text: &str) -> Result<u32, String> {
    match text.parse() {
        Ok(days @ (7 | 30 | 90)) => Ok(days),
        _ => Err("7, 30 or 90".to_owned()),
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Accounts,
    Applications,
    Models,
}

type Rows = Vec<Vec<String>>;

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.chars().filter(|letter| !letter.is_control()).collect(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn all(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn connected(answer: &Value) -> Rows {
    let mine = all(&answer["connections"]).iter().filter(|found| !text(&found["id"]).starts_with(AI));
    mine.map(|found| ["id", "provider", "label", "account", "status"].map(|name| text(&found[name])).to_vec()).collect()
}

fn available(answer: &Value) -> Rows {
    let listed = all(&answer["providers"]).iter();
    listed.map(|found| ["key", "name", "description"].map(|name| text(&found[name])).to_vec()).collect()
}

fn models(answer: &Value) -> Rows {
    all(&answer["models"]).iter().map(|found| ["id", "name"].map(|name| text(&found[name])).to_vec()).collect()
}

fn applications(answer: &Value) -> Rows {
    all(answer).iter().map(|found| ["id", "name"].map(|name| text(&found[name])).to_vec()).collect()
}

fn items(answer: &Value) -> Rows {
    let row = |found: &Value| {
        let state = [&found["status"], &found["activity"]["text"]].map(text).into_iter().find(|said| !said.is_empty());
        let state = state.unwrap_or_default();
        vec![text(&found["id"]), text(&found["workflow"]), state, text(&found["title"])]
    };
    all(answer).iter().map(row).collect()
}

fn account(found: &Value) -> Vec<String> {
    let windows = all(&found["windows"]).iter();
    let used = windows.map(|window| format!("{} {:.0}%", text(&window["label"]), window["usedPercent"].as_f64().unwrap_or(0.0)));
    let used: Vec<String> = used.collect();
    let said = if found["status"] == "error" { text(&found["error"]) } else { used.join("  ") };
    vec![text(&found["name"]), text(&found["account"]), text(&found["plan"]), said]
}

fn accounts(answer: &Value) -> Rows {
    all(&answer["accounts"]).iter().map(account).collect()
}

fn usage(answer: &Value) -> Rows {
    let row = |name: String, share: &Value, tokens: u64| {
        let cost = format!("${:.2}", share["costUsd"].as_f64().unwrap_or(0.0));
        vec![name, cost, format!("{tokens} tokens"), format!("{} calls", text(&share["calls"]))]
    };
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let totals = &answer["totals"];
    let tokens = ["input", "output", "cacheRead", "cacheWrite"].iter().map(|name| number(&totals[*name])).sum();
    let mut rows = vec![row("total".to_owned(), totals, tokens)];
    rows.extend(all(&answer["byModel"]).iter().map(|found| row(text(&found["name"]), found, number(&found["tokens"]))));
    rows
}

pub fn table(rows: &Rows) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let wide = |at: usize| rows.iter().filter_map(|row| row.get(at)).map(|cell| cell.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(wide).collect();
    let line = |row: &Vec<String>| {
        let cells = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}"));
        cells.collect::<Vec<_>>().join("  ").trim_end().to_owned()
    };
    rows.iter().map(line).collect()
}

fn shown(listing: &Listing, answer: &Value, rows: fn(&Value) -> Rows, none: &str) -> ExitCode {
    if listing.json {
        println!("{}", serde_json::to_string_pretty(answer).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    let rows = rows(answer);
    table(&rows).iter().for_each(|line| println!("{line}"));
    if rows.is_empty() {
        eprintln!("{none}");
    }
    ExitCode::SUCCESS
}

async fn got(api: &Api, path: &str) -> Result<Value, String> {
    Ok(api.get(path).await?)
}

fn safe(id: &str) -> Result<&str, String> {
    let fine = !id.is_empty() && id.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_:.@".contains(letter));
    if fine && !id.contains("..") { Ok(id) } else { Err(format!("`{id}` is not an id")) }
}

pub fn listed(kind: Kind, listing: &Listing, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let api = servers::reach(place, data)?;
    let (path, rows, none): (_, fn(&Value) -> Rows, _) = match kind {
        Kind::Accounts => ("/api/usage/limits", accounts, "no AI account is connected"),
        Kind::Applications => ("/api/applications", applications, "there is no application"),
        Kind::Models => ("/api/models", models, "no connected provider listed a model"),
    };
    let answer = login::runtime()?.block_on(got(&api, path))?;
    Ok(shown(listing, &answer, rows, none))
}

pub fn connectors(args: &Connectors, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let api = servers::reach(place, data)?;
    let runtime = login::runtime()?;
    match &args.action {
        None => {
            let answer = runtime.block_on(got(&api, "/api/connections"))?;
            Ok(shown(&args.listing, &answer, connected, "nothing is connected"))
        }
        Some(ConnectorAction::Available) => {
            let answer = runtime.block_on(got(&api, "/api/connections"))?;
            Ok(shown(&args.listing, &answer, available, "no connector is installed"))
        }
        Some(ConnectorAction::Connect) => {
            let url = format!("{}{SETTINGS}", api.base);
            println!("{url}");
            crate::open_in_browser(&url);
            Ok(ExitCode::SUCCESS)
        }
        Some(ConnectorAction::Disconnect { id }) => {
            runtime.block_on(api.delete(&format!("/api/connections/{}", safe(id)?)))?;
            println!("disconnected {id}");
            Ok(ExitCode::SUCCESS)
        }
    }
}

async fn application(api: &Api, wanted: &str) -> Result<String, String> {
    let known = got(api, "/api/applications").await?;
    let same = |found: &&Value| found["id"] == wanted || text(&found["name"]).eq_ignore_ascii_case(wanted);
    let found: Vec<&Value> = all(&known).iter().filter(same).collect();
    match found.as_slice() {
        [only] => Ok(text(&only["id"])),
        [] => Err(format!("there is no application called {wanted}")),
        _ => Err(format!("more than one application is called {wanted}; use its id")),
    }
}

pub fn item_list(args: &Items, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let api = servers::reach(place, data)?;
    login::runtime()?.block_on(async {
        let acted = |id: &str, action: &str| Ok::<_, String>(format!("/api/items/{}/{action}", safe(id)?));
        match &args.action {
            Some(ItemAction::Cancel { id }) => {
                api.post(&acted(id, "cancel")?, &serde_json::json!({})).await?;
                println!("cancelled {id}");
                Ok(ExitCode::SUCCESS)
            }
            Some(ItemAction::Rerun { id }) => {
                api.post(&acted(id, "rerun")?, &serde_json::json!({})).await?;
                println!("running {id} again");
                Ok(ExitCode::SUCCESS)
            }
            None => {
                let path = match &args.application {
                    Some(wanted) => format!("/api/items?application={}", safe(&application(&api, wanted).await?)?),
                    None => "/api/items".to_owned(),
                };
                let answer = got(&api, &path).await?;
                Ok(shown(&args.listing, &answer, items, "there is no item"))
            }
        }
    })
}

pub fn usage_report(args: &Usage, place: &Where, data: &Path) -> Result<ExitCode, String> {
    let api = servers::reach(place, data)?;
    let answer = login::runtime()?.block_on(got(&api, &format!("/api/usage?days={}", args.days)))?;
    Ok(shown(&args.listing, &answer, usage, "nothing was used"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rows_line_up_by_column_and_have_no_trailing_space() {
        let rows = vec![vec!["a".to_owned(), "ação".to_owned(), "x".to_owned()], vec!["long".to_owned(), "b".to_owned()]];
        assert_eq!(table(&rows), ["a     ação  x", "long  b"]);
        assert!(table(&Vec::new()).is_empty());
    }

    #[test]
    fn what_the_server_lists_becomes_rows() {
        let connections = json!({ "connections": [
            { "id": "c1", "provider": "p", "label": "P", "account": "ana", "status": "ok" },
            { "id": "ai:x:1", "provider": "x", "label": "X", "account": "k", "status": "ok" },
        ] });
        assert_eq!(connected(&connections), [["c1", "p", "P", "ana", "ok"]]);
        let listed = json!([{ "id": "i1", "workflow": "w", "status": null, "activity": { "text": "Esperando" }, "title": "T" }]);
        assert_eq!(items(&listed), [["i1", "w", "Esperando", "T"]]);
        let limits = json!({ "accounts": [
            { "name": "A", "account": "ana", "plan": "Max", "status": "ok", "windows": [{ "label": "5 h", "usedPercent": 41.6 }] },
            { "name": "B", "account": "", "plan": null, "status": "error", "error": "refused", "windows": [] },
        ] });
        assert_eq!(accounts(&limits), [["A", "ana", "Max", "5 h 42%"], ["B", "", "", "refused"]]);
        let report = json!({ "totals": { "costUsd": 1.5, "input": 10, "output": 5, "calls": 2 },
            "byModel": [{ "name": "M", "costUsd": 1.5, "tokens": 15, "calls": 2 }] });
        assert_eq!(usage(&report), [["total", "$1.50", "15 tokens", "2 calls"], ["M", "$1.50", "15 tokens", "2 calls"]]);
    }

    #[test]
    fn what_a_server_says_never_moves_the_cursor_and_an_id_never_leaves_its_path() {
        assert_eq!(text(&json!("a\u{1b}[2Jb")), "a[2Jb");
        assert!(safe("c-1:x@y.z").is_ok());
        for bad in ["", "../x", "a/b", "a?b", "a..b"] {
            assert!(safe(bad).is_err(), "{bad}");
        }
    }
}
