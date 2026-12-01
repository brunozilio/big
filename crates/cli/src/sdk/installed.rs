use std::fs::{File, OpenOptions};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::git;

pub const LINKS: &str = server::LINKS_FOLDER;
const STORE: &str = "sdks";
const LOCK: &str = ".lock";
const RECORD: &str = "record.json";

const KNOWN: [&str; 18] = [
    "agents",
    "connectors",
    "context",
    "devices",
    "hooks",
    "mcp-channels",
    "openers",
    "plugins",
    "prompt-notes",
    "providers",
    "retired.json",
    "schemas",
    "sdk",
    "skills",
    "tool-notes",
    "tools",
    "ui",
    "workflows",
];

#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub source: String,
    pub reference: String,
    pub name: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub source: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub path: String,
    pub commit: String,
    pub installed_at: String,
}

pub struct Sdks {
    data: PathBuf,
}

fn failed(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

fn command() -> String {
    format!("{} sdk", brand::COMMAND)
}

pub(super) fn named(name: &str) -> Result<&str, String> {
    let fine = name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if fine { Ok(name) } else { Err(format!("Invalid SDK name: {name}")) }
}

fn present(name: &str) -> Result<&str, String> {
    let mut parts = Path::new(name).components();
    let plain = matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None));
    if plain && !name.starts_with('.') && !name.ends_with('/') {
        Ok(name)
    } else {
        Err(format!("Invalid SDK name: {name}"))
    }
}

pub(super) fn subfolder(path: &str) -> Result<PathBuf, String> {
    let given = Path::new(path.trim());
    let plain = given.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain || path.trim().starts_with('-') {
        return Err(format!("--path must stay inside the repository: {path}"));
    }
    Ok(given.components().filter(|part| matches!(part, Component::Normal(_))).collect())
}

fn is_url(source: &str) -> bool {
    if source.contains("://") {
        return true;
    }
    let colon = source.find(':');
    let slash = source.find('/').unwrap_or(source.len());
    colon.is_some_and(|at| at > 1 && at < slash)
}

pub(super) fn checked(source: &str) -> Result<(), String> {
    if source.starts_with('-') {
        return Err(format!("Unsupported option: {source}"));
    }
    let (scheme, rest) = source.split_once("://").unwrap_or(("", source));
    let plain = scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !plain || (scheme.is_empty() && source.contains("::")) {
        return Err("The SDK source must be a Git URL or a folder".to_owned());
    }
    if scheme.is_empty() {
        return Ok(());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let held = authority.rsplit_once('@').is_some_and(|(user, _)| web || user.contains(':'));
    if held {
        return Err("The SDK source must not contain credentials; use your Git credentials instead".to_owned());
    }
    Ok(())
}

pub(super) fn name_from(source: &str) -> String {
    let trimmed = source.trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or_default();
    last.strip_suffix(".git").unwrap_or(last).to_owned()
}

pub(super) fn layer(folder: &Path) -> Result<(), String> {
    let shipped = content::builtin_paths();
    recognized(folder, shipped.iter().filter_map(|path| path.split('/').next()))
}

fn recognized<'a>(folder: &Path, shipped: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let layer = content::Layer::of(folder)?;
    let root = layer.root.canonicalize().map_err(failed(&layer.root))?;
    let whole = folder.canonicalize().map_err(failed(folder))?;
    if !root.starts_with(&whole) {
        return Err(format!("{} leaves {}", layer.root.display(), folder.display()));
    }
    let mut known = KNOWN.iter().copied().chain(shipped);
    if known.any(|name| root.join(name).exists()) {
        return Ok(());
    }
    Err(format!(
        "{} holds no agents, workflows, connectors or other content; to write the workflow SDK into a folder, use {} package",
        folder.display(),
        command()
    ))
}

pub(super) fn inside(tree: &Path, path: &Path) -> Result<PathBuf, String> {
    let root = tree.canonicalize().map_err(failed(tree))?;
    let wanted = root.join(path);
    let found = wanted.canonicalize().map_err(|_| format!("there is no folder {} in the source", path.display()))?;
    if !found.starts_with(&root) || !found.is_dir() {
        return Err(format!("--path must be a folder inside the repository: {}", path.display()));
    }
    Ok(found)
}

fn pointed(link: &Path) -> Option<PathBuf> {
    std::fs::read_link(link).ok()
}

impl Sdks {
    pub fn at(data: &Path) -> Self {
        Self { data: data.to_path_buf() }
    }

    fn links(&self) -> PathBuf {
        self.data.join(LINKS)
    }

    fn store(&self) -> PathBuf {
        self.data.join(STORE)
    }

    fn versions(&self, name: &str) -> PathBuf {
        self.store().join(name)
    }

    fn record_file(&self, name: &str) -> PathBuf {
        self.versions(name).join(RECORD)
    }

    fn held(&self) -> Result<File, String> {
        let store = self.store();
        std::fs::create_dir_all(&store).map_err(failed(&store))?;
        let path = store.join(LOCK);
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(failed(&path))?;
        file.lock().map_err(failed(&path))?;
        Ok(file)
    }

    fn record(&self, name: &str) -> Option<Record> {
        let record: Record = serde_json::from_slice(&std::fs::read(self.record_file(name)).ok()?).ok()?;
        let ours = pointed(&self.links().join(name)).is_some_and(|target| target.starts_with(self.versions(name)));
        (ours && record.name == name).then_some(record)
    }

    fn keep(&self, record: &Record) -> Result<(), String> {
        let (path, fresh) = (self.record_file(&record.name), self.versions(&record.name).join(".record.new"));
        let text = serde_json::to_string_pretty(record).map_err(|error| error.to_string())?;
        std::fs::write(&fresh, text).map_err(failed(&fresh))?;
        std::fs::rename(&fresh, &path).map_err(failed(&path))
    }

    fn point(&self, name: &str, target: &Path) -> Result<(), String> {
        let links = self.links();
        std::fs::create_dir_all(&links).map_err(failed(&links))?;
        let fresh = links.join(format!(".{name}.new"));
        let _ = std::fs::remove_file(&fresh);
        std::os::unix::fs::symlink(target, &fresh).map_err(failed(&fresh))?;
        let link = links.join(name);
        std::fs::rename(&fresh, &link).map_err(|error| {
            let _ = std::fs::remove_file(&fresh);
            failed(&link)(error)
        })
    }

    pub fn install(&self, wanted: &Wanted) -> Result<String, String> {
        checked(&wanted.source)?;
        if wanted.reference.starts_with('-') {
            return Err(format!("Unsupported option: {}", wanted.reference));
        }
        let path = subfolder(&wanted.path)?;
        if !Path::new(&wanted.source).exists() && is_url(&wanted.source) {
            return self.cloned(wanted, &path);
        }
        self.live(wanted, &path)
    }

    fn free(&self, name: &str) -> Result<(), String> {
        if std::fs::symlink_metadata(self.links().join(name)).is_ok() {
            return Err(format!("{name} is already installed: run {} update {name}", command()));
        }
        Ok(())
    }

    fn live(&self, wanted: &Wanted, path: &Path) -> Result<String, String> {
        let hint = || format!("to write the workflow SDK into a folder, use {} package {}", command(), wanted.source);
        let source = Path::new(&wanted.source);
        let folder = source.canonicalize().map_err(|_| format!("there is no folder {}; {}", wanted.source, hint()))?;
        if folder.components().any(|part| part.as_os_str() == "node_modules") {
            return Err(format!("{} is inside node_modules; {}", wanted.source, hint()));
        }
        if !folder.is_dir() {
            return Err(format!("{} is not a folder", folder.display()));
        }
        if !wanted.reference.is_empty() {
            return Err(format!(
                "--ref needs a Git URL: a folder is read as it is on disk (use file://{} to install a revision)",
                folder.display()
            ));
        }
        let target = inside(&folder, path)?;
        layer(&target)?;
        let name = wanted.name.clone().unwrap_or_else(|| name_from(&folder.to_string_lossy()));
        let name = named(&name)?;
        let _held = self.held()?;
        self.free(name)?;
        self.point(name, &target)?;
        Ok(format!("{name} installed, read live from {}", target.display()))
    }

    fn cloned(&self, wanted: &Wanted, path: &Path) -> Result<String, String> {
        let name = wanted.name.clone().unwrap_or_else(|| name_from(&wanted.source));
        let name = named(&name)?.to_owned();
        let _held = self.held()?;
        self.free(&name)?;
        let record = Record {
            name: name.clone(),
            source: wanted.source.clone(),
            reference: wanted.reference.clone(),
            path: path.to_string_lossy().into_owned(),
            commit: String::new(),
            installed_at: String::new(),
        };
        let done = self.fetched(&record)?;
        let commit = done.map(|done| done.commit).unwrap_or_default();
        Ok(format!("{name} installed at {}", short(&commit)))
    }

    fn fetched(&self, record: &Record) -> Result<Option<Record>, String> {
        let versions = self.versions(&record.name);
        let made = versions.exists();
        std::fs::create_dir_all(&versions).map_err(failed(&versions))?;
        let tree = versions.join(format!(".new-{}", platform::unique()));
        let _ = std::fs::remove_dir_all(&tree);
        let done = self.swapped(record, &tree);
        let _ = std::fs::remove_dir_all(&tree);
        if done.is_err() && !made {
            let _ = std::fs::remove_dir_all(&versions);
        }
        done
    }

    fn swapped(&self, record: &Record, tree: &Path) -> Result<Option<Record>, String> {
        git::clone(&record.source, tree)?;
        let commit = git::commit_of(tree, &record.reference)?;
        if commit == record.commit {
            return Ok(None);
        }
        git::checkout(tree, &commit)?;
        layer(&inside(tree, Path::new(&record.path))?)?;
        let versions = self.versions(&record.name);
        let version = versions.join(&commit);
        let before = pointed(&self.links().join(&record.name)).filter(|target| target.starts_with(&versions));
        if !before.as_ref().is_some_and(|target| target.starts_with(&version)) {
            let _ = std::fs::remove_dir_all(&version);
            std::fs::rename(tree, &version).map_err(failed(&version))?;
            self.point(&record.name, &version.join(&record.path))?;
        }
        let done = Record { commit, installed_at: jiff::Timestamp::now().to_string(), ..record.clone() };
        self.keep(&done)?;
        self.prune(&versions, &version, before.as_deref());
        Ok(Some(done))
    }

    fn prune(&self, versions: &Path, current: &Path, before: Option<&Path>) {
        let Ok(entries) = std::fs::read_dir(versions) else { return };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() && path != current && !before.is_some_and(|target| target.starts_with(&path)) {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }

    fn names(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.links()) else { return Vec::new() };
        let mut found: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink() || kind.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        found.sort();
        found
    }

    pub fn list(&self) -> String {
        let rows: Vec<[String; 6]> = self.names().iter().map(|name| self.row(name)).collect();
        if rows.is_empty() { "No SDK is installed.".to_owned() } else { table(&rows) }
    }

    fn row(&self, name: &str) -> [String; 6] {
        let or_dash = |text: &str| if text.is_empty() { "-".to_owned() } else { text.to_owned() };
        match self.record(name) {
            Some(record) => [
                name.to_owned(),
                short(&record.commit).to_owned(),
                or_dash(&record.reference),
                or_dash(&record.path),
                record.source.clone(),
                record.installed_at.chars().take(10).collect(),
            ],
            None => {
                let link = self.links().join(name);
                let source = pointed(&link).unwrap_or(link);
                let dash = || "-".to_owned();
                [name.to_owned(), dash(), dash(), dash(), source.display().to_string(), dash()]
            }
        }
    }

    pub fn update(&self, name: Option<&str>) -> Result<String, String> {
        let names = match name {
            Some(name) => {
                self.known(present(name)?)?;
                vec![name.to_owned()]
            }
            None => self.names(),
        };
        let _held = self.held()?;
        let mut lines = Vec::new();
        let mut broken = Vec::new();
        for name in &names {
            match self.updated(name) {
                Ok(line) => lines.push(line),
                Err(error) => broken.push(format!("{name}: {error}")),
            }
        }
        if broken.is_empty() {
            return Ok(if lines.is_empty() { "No SDK is installed.".to_owned() } else { lines.join("\n") });
        }
        Err(lines.into_iter().chain(broken).collect::<Vec<_>>().join("\n"))
    }

    fn updated(&self, name: &str) -> Result<String, String> {
        let Some(record) = self.record(name) else {
            return Ok(format!("{name} is read live from its folder and needs no update"));
        };
        Ok(match self.fetched(&record)? {
            Some(done) => format!("{name} updated to {}", short(&done.commit)),
            None => format!("{name} is already up to date"),
        })
    }

    fn known(&self, name: &str) -> Result<(), String> {
        match std::fs::symlink_metadata(self.links().join(name)) {
            Ok(_) => Ok(()),
            Err(_) => Err(format!("{name} is not installed")),
        }
    }

    pub fn uninstall(&self, name: &str) -> Result<String, String> {
        let name = present(name)?;
        self.known(name)?;
        let _held = self.held()?;
        let link = self.links().join(name);
        let linked = std::fs::symlink_metadata(&link).is_ok_and(|meta| meta.file_type().is_symlink());
        if !linked {
            return Err(format!(
                "{} is a folder of its own, not something {} installed; remove it by hand",
                link.display(),
                command()
            ));
        }
        let ours = pointed(&link).is_some_and(|target| target.starts_with(self.versions(name)));
        std::fs::remove_file(&link).map_err(failed(&link))?;
        if ours {
            let versions = self.versions(name);
            std::fs::remove_dir_all(&versions).map_err(failed(&versions))?;
        }
        Ok(format!("{name} uninstalled"))
    }
}

pub(super) fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub(super) fn table(rows: &[[String; 6]]) -> String {
    let head = ["NAME", "COMMIT", "REF", "PATH", "SOURCE", "INSTALLED"].map(str::to_owned);
    let all: Vec<&[String; 6]> = std::iter::once(&head).chain(rows).collect();
    let width = |column: usize| all.iter().map(|row| row[column].chars().count()).max().unwrap_or_default();
    let widths: Vec<usize> = (0..head.len()).map(width).collect();
    let line = |row: &[String; 6]| {
        let cells: Vec<String> = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:width$}")).collect();
        cells.join("  ").trim_end().to_owned()
    };
    all.into_iter().map(line).collect::<Vec<_>>().join("\n")
}

pub fn load(data: &Path) {
    let _ = content::use_links(content::linked_roots(&data.join(LINKS)));
}

#[cfg(test)]
#[path = "installed_tests.rs"]
mod tests;
