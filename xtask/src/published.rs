use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Value, json};

pub const LEDGER: &str = "content/published.json";
pub const RETIRED: &str = "content/retired.json";
const PLUGINS: &str = "content/connectors";
const FILE: &str = "published.json";
const CORE_KIND: &str = "route:";

pub type Core = BTreeSet<String>;
pub type Plugins = BTreeMap<String, BTreeSet<String>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Successor {
    By(String),
    Removed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retired {
    pub from: String,
    pub to: Successor,
}

pub struct Ledgers<'a> {
    pub path: &'a str,
    pub retired_at: &'a str,
    pub current: &'a BTreeSet<String>,
    pub ledger: &'a BTreeSet<String>,
    pub before: &'a BTreeSet<String>,
    pub retired: &'a [Retired],
}

pub fn check(given: &Ledgers) -> Vec<String> {
    let retired: BTreeSet<&str> = given.retired.iter().map(|retired| retired.from.as_str()).collect();
    let gone = |id: &&String| !given.current.contains(*id) && !retired.contains(id.as_str());
    let mut found: Vec<String> = given
        .current
        .difference(given.ledger)
        .map(|id| format!("published-id {id}: new id, add it with `xtask conformance --publish`"))
        .collect();
    found.extend(given.ledger.iter().filter(gone).map(|id| {
        format!(
            "published-id {id}: removed without retirement; keep it, or retire it in {} after migrating",
            given.retired_at
        )
    }));
    found.extend(given.before.difference(given.ledger).map(|id| {
        format!("published-id {id}: left {}; a published id is retired, never deleted from the ledger", given.path)
    }));
    for entry in given.retired {
        if given.current.contains(&entry.from) {
            found.push(format!("published-id {}: retired, so it cannot be published again", entry.from));
        }
        if let Successor::By(to) = &entry.to
            && !given.current.contains(to)
        {
            found.push(format!("published-id {}: retired in favor of {to}, which is not published", entry.from));
        }
    }
    found
}

pub fn ids_of(text: &str) -> Result<BTreeSet<String>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("the ledger does not read: {error}"))?;
    let listed = value["ids"].as_array().ok_or("the ledger has no ids list")?;
    listed
        .iter()
        .map(|id| id.as_str().filter(|id| !id.is_empty()).map(str::to_owned).ok_or_else(|| format!("{id} is not an id")))
        .collect()
}

fn core_ids_of(text: &str) -> Result<BTreeSet<String>, String> {
    Ok(ids_of(text)?.into_iter().filter(|id| id.starts_with(CORE_KIND)).collect())
}

fn retired_entry(entry: &Value) -> Result<Retired, String> {
    let shown = || format!("the retired id {entry}");
    let from =
        entry["from"].as_str().filter(|from| !from.is_empty()).ok_or_else(|| format!("{} has no from", shown()))?;
    let to = match entry.get("to") {
        Some(Value::String(to)) if !to.is_empty() => Successor::By(to.clone()),
        Some(Value::Null) => {
            let reason = entry["reason"].as_str().filter(|reason| !reason.trim().is_empty());
            let reason =
                reason.ok_or_else(|| format!("{} is removed with \"to\": null but says no reason", shown()))?;
            Successor::Removed { reason: reason.to_owned() }
        }
        _ => return Err(format!("{} says no to: name what replaces it, or \"to\": null with a reason", shown())),
    };
    Ok(Retired { from: from.to_owned(), to })
}

fn retired_in(text: &str, field: &str) -> Result<Vec<Retired>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("the retired ids do not read: {error}"))?;
    match value.get(field) {
        None => Ok(Vec::new()),
        Some(Value::Array(listed)) => listed.iter().map(retired_entry).collect(),
        Some(_) => Err(format!("{field} is not a list")),
    }
}

pub fn retired_of(text: &str) -> Result<Vec<Retired>, String> {
    retired_in(text, "ids")
}

pub fn ledger_text(ids: &BTreeSet<String>, retired: Option<&Value>) -> String {
    let mut ledger = json!({ "schema_version": 1, "ids": ids });
    if let Some(retired) = retired {
        ledger["retired"] = retired.clone();
    }
    let text = serde_json::to_string_pretty(&ledger).unwrap_or_default();
    format!("{text}\n")
}

fn read(root: &Path, path: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(path)).map_err(|error| format!("{path} does not read: {error}"))
}

fn held(root: &Path, path: &str) -> Result<String, String> {
    if root.join(path).exists() { read(root, path) } else { Ok(ledger_text(&BTreeSet::new(), None)) }
}

fn ledger_of(folder: &str) -> String {
    format!("{PLUGINS}/{folder}/{FILE}")
}

fn core_findings(root: &Path, current: &Core) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let ledger = ids_of(&read(root, LEDGER)?)?;
    let retired = retired_of(&read(root, RETIRED)?)?;
    let before = crate::history::committed(root, LEDGER, core_ids_of)?;
    let retired_at = format!("{RETIRED} (ids)");
    let given =
        Ledgers { path: LEDGER, retired_at: &retired_at, current, ledger: &ledger, before: &before, retired: &retired };
    let mut found = check(&given);
    let strange = ledger.iter().chain(retired.iter().map(|entry| &entry.from)).filter(|id| !id.starts_with(CORE_KIND));
    found.extend(strange.map(|id| format!("published-id {id}: belongs to the {FILE} beside its plugin, not to {LEDGER}")));
    Ok(found)
}

fn plugin_findings(
    root: &Path,
    folder: &str,
    current: &BTreeSet<String>,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let path = ledger_of(folder);
    let text = held(root, &path)?;
    let ledger = ids_of(&text).map_err(|why| format!("{path}: {why}"))?;
    let retired = retired_in(&text, "retired").map_err(|why| format!("{path}: {why}"))?;
    let before = crate::history::committed(root, &path, ids_of)?;
    let retired_at = format!("{path} (retired)");
    Ok(check(&Ledgers {
        path: &path,
        retired_at: &retired_at,
        current,
        ledger: &ledger,
        before: &before,
        retired: &retired,
    }))
}

pub fn findings(root: &Path, core: &Core, plugins: &Plugins) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut found = core_findings(root, core)?;
    for (folder, current) in plugins {
        found.extend(plugin_findings(root, folder, current)?);
    }
    Ok(found)
}

fn grown(root: &Path, path: &str, current: &BTreeSet<String>) -> Result<usize, Box<dyn std::error::Error>> {
    let text = held(root, path)?;
    let value: Value = serde_json::from_str(&text)?;
    let mut ledger = ids_of(&text)?;
    let before = ledger.len();
    ledger.extend(current.iter().cloned());
    std::fs::write(root.join(path), ledger_text(&ledger, value.get("retired")))?;
    Ok(ledger.len() - before)
}

pub fn publish(
    root: &Path,
    core: &Core,
    plugins: &Plugins,
) -> Result<BTreeMap<String, usize>, Box<dyn std::error::Error>> {
    let mut added = BTreeMap::from([(LEDGER.to_owned(), grown(root, LEDGER, core)?)]);
    for (folder, current) in plugins {
        let path = ledger_of(folder);
        added.insert(path.clone(), grown(root, &path, current)?);
    }
    Ok(added)
}

#[cfg(test)]
mod tests;
