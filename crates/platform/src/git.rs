use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::bounded::{Bounds, Ended};

const NOWHERE: &str = "/dev/null";

const SETTLED: [&str; 4] =
    ["core.fsmonitor=false", "core.pager=cat", "protocol.ext.allow=never", "diff.ignoreSubmodules=dirty"];

const READS_RUN_NOTHING: [&str; 1] = ["log.showSignature=false"];

const STAYS_IN_THE_REPOSITORY: [&str; 3] =
    ["fetch.recurseSubmodules=false", "submodule.recurse=false", "push.recurseSubmodules=no"];

const NO_SIGNER: &str = "false";

const SIGNING_PROGRAMS: [&str; 4] = ["gpg.program", "gpg.ssh.program", "gpg.x509.program", "gpg.ssh.defaultKeyCommand"];

const UNASKED_READS: [&str; 4] =
    ["core.hooksPath=/dev/null", "gpg.program=false", "gpg.ssh.program=false", "gpg.x509.program=false"];

const PLAIN_DIFF: &str = r#"f() { diff -u -- "$2" "$5"; true; }; f"#;
const PLAIN_TEXT: &str = "cat";

const DRIVER_COMMANDS: [&str; 3] = ["clean", "smudge", "process"];
const DIFF_COMMANDS: [&str; 2] = ["textconv", "command"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    ReadOnly,
    Approved,
}

const SCAN_WAIT: Duration = Duration::from_secs(10);
const SCAN_MOST: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Driver {
    section: &'static str,
    name: String,
}

type Setting = (String, String);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drivers {
    drivers: BTreeSet<Driver>,
    programs: Vec<Setting>,
    reach: Vec<Setting>,
    unread: bool,
}

impl Drivers {
    pub fn of(cwd: &Path) -> Drivers {
        match scanned(cwd) {
            Some(entries) => Drivers {
                drivers: drivers_in(&names(&entries)),
                programs: programs_in(&entries),
                reach: lazily(cwd, &entries),
                unread: false,
            },
            None => Drivers { unread: true, ..Drivers::default() },
        }
    }

    pub fn none() -> Drivers {
        Drivers::default()
    }
}

static NARROWED: OnceLock<Vec<Setting>> = OnceLock::new();
static LAZILY: OnceLock<Lazily> = OnceLock::new();

pub type Lazily = fn(&Path) -> Option<Vec<(String, String)>>;

const FETCHED_FROM: &str = "origin";

pub fn only_over(scheme: &str, lazily: Lazily) {
    let _ = LAZILY.set(lazily);
    let settings = [
        ("protocol.allow".to_owned(), "never".to_owned()),
        (format!("protocol.{scheme}.allow"), "always".to_owned()),
        ("http.followRedirects".to_owned(), "false".to_owned()),
    ];
    let _ = NARROWED.set(settings.into());
}

fn closed() -> Vec<Setting> {
    let allows = NARROWED.get().into_iter().flatten().filter(|(key, _)| key.ends_with(".allow"));
    allows.map(|(key, _)| (key.clone(), "never".to_owned())).collect()
}

fn promised(entry: &Entry) -> Option<&str> {
    if entry.key == "extensions.partialclone" {
        return Some(&entry.value);
    }
    let (name, last) = entry.key.strip_prefix("remote.")?.rsplit_once('.')?;
    matches!(last, "promisor" | "partialclonefilter").then_some(name)
}

fn astray(entry: &Entry) -> bool {
    entry.own() && (entry.key.ends_with(".proxy") || promised(entry).is_some_and(|name| name != FETCHED_FROM))
}

fn lazily(cwd: &Path, entries: &[Entry]) -> Vec<Setting> {
    let Some(reach) = LAZILY.get() else { return Vec::new() };
    if entries.iter().any(astray) {
        return closed();
    }
    if !entries.iter().any(|entry| promised(entry).is_some()) {
        return Vec::new();
    }
    reach(cwd).unwrap_or_else(closed)
}

pub fn goes_astray(cwd: &Path) -> bool {
    scanned(cwd).is_none_or(|entries| entries.iter().any(astray))
}

pub const HELPER_COMMAND: &str = "git-credential";

pub fn lending_program(file: &Path) -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("!\"{}\" {HELPER_COMMAND} \"{}\"", exe.display(), file.display())
}

fn lends(helper: &str) -> bool {
    let Some(start) = lending_program(Path::new("")).strip_suffix("\"").map(str::to_owned) else { return false };
    let file = helper.strip_prefix(&start).and_then(|rest| rest.strip_suffix('"'));
    file.is_some_and(|file| !file.is_empty() && !file.contains(['"', '$', '`', '\\', '\n']))
}

pub fn command(cwd: &Path) -> Command {
    command_without(cwd, &Drivers::of(cwd))
}

pub fn command_without(cwd: &Path, drivers: &Drivers) -> Command {
    let mut command = hardened(cwd);
    let mut settings: Vec<Setting> =
        drivers.drivers.iter().filter(|driver| driver.section != "diff").flat_map(emptied).collect();
    settings.extend(drivers.programs.iter().cloned());
    settings.extend(NARROWED.get().into_iter().flatten().cloned());
    settings.extend(drivers.reach.iter().cloned());
    if drivers.unread {
        command.env(COUNT, UNREADABLE);
    } else if !settings.is_empty() {
        let inherited = std::env::var(COUNT).ok().filter(|_| !crate::confine::active());
        command.envs(numbered(settings, inherited.as_deref()));
    }
    command
}

const COUNT: &str = "GIT_CONFIG_COUNT";
const UNREADABLE: &str = "the configuration of this repository could not be read";

fn written(setting: &str) -> Setting {
    let (key, value) = setting.split_once('=').unwrap_or((setting, ""));
    (key.to_owned(), value.to_owned())
}

fn numbered(settings: Vec<Setting>, inherited: Option<&str>) -> Vec<Setting> {
    let first = inherited.and_then(|count| count.trim().parse::<usize>().ok()).unwrap_or(0);
    let last = first + settings.len();
    let mut environment = Vec::new();
    for (at, (key, value)) in (first..).zip(settings) {
        environment.push((format!("GIT_CONFIG_KEY_{at}"), key));
        environment.push((format!("GIT_CONFIG_VALUE_{at}"), value));
    }
    environment.push((COUNT.to_owned(), last.to_string()));
    environment
}

pub fn environment(cwd: &Path, inherited: Option<&str>, run: Run) -> Vec<(String, String)> {
    let mut settings: Vec<Setting> = SETTLED.iter().chain(&READS_RUN_NOTHING).map(|one| written(one)).collect();
    let held = Drivers::of(cwd);
    settings.extend(held.drivers.iter().flat_map(emptied));
    if run == Run::ReadOnly {
        settings.extend(UNASKED_READS.iter().map(|one| written(one)));
        settings.extend(held.programs);
    }
    let mut environment = Vec::new();
    if run == Run::ReadOnly {
        environment.push(("GIT_OPTIONAL_LOCKS".to_owned(), "0".to_owned()));
    }
    environment.extend(numbered(settings, inherited));
    if held.unread {
        environment.retain(|(name, _)| name != COUNT);
        environment.push((COUNT.to_owned(), UNREADABLE.to_owned()));
    }
    environment
}

pub fn emptied_filters(cwd: &Path) -> BTreeSet<String> {
    Drivers::of(cwd).drivers.into_iter().filter(|driver| driver.section == "filter").map(|driver| driver.name).collect()
}

fn emptied(driver: &Driver) -> Vec<Setting> {
    let Driver { section, name } = driver;
    let one = |key: String, value: &str| (key, value.to_owned());
    if *section == "gpg" {
        return vec![one(name.clone(), NO_SIGNER)];
    }
    if *section == "diff" {
        let harmless = if name.ends_with(".textconv") { PLAIN_TEXT } else { PLAIN_DIFF };
        return vec![one(name.clone(), harmless)];
    }
    let mut settings: Vec<Setting> =
        DRIVER_COMMANDS.iter().map(|run| one(format!("filter.{name}.{run}"), "")).collect();
    settings.push(one(format!("filter.{name}.required"), "false"));
    settings
}

fn hardened(cwd: &Path) -> Command {
    let mut command = crate::command("git");
    command.args(["--no-pager", "--no-optional-locks"]);
    for setting in SETTLED.iter().chain(&READS_RUN_NOTHING).chain(&STAYS_IN_THE_REPOSITORY) {
        command.args(["-c", setting]);
    }
    command.arg("-c").arg(format!("core.hooksPath={NOWHERE}"));
    command.current_dir(cwd).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0");
    crate::confine::as_owner_of(&mut command, cwd);
    command
}

const NAMES_A_PROGRAM: &str = r"^(filter\..*\.(clean|smudge|process)|diff\..*\.(textconv|command)|diff\.external|gpg\.(ssh\.|x509\.)?program|gpg\.ssh\.defaultkeycommand|core\.(sshcommand|gitproxy|askpass|alternaterefscommand)|credential\.(.*\.)?helper|remote\..*\.(uploadpack|receivepack|vcs|promisor|partialclonefilter|proxy)|extensions\.partialclone|http\.(.*\.)?proxy|merge\..*\.driver|gc\.recentobjectshook)$";

struct Entry {
    scope: String,
    key: String,
    value: String,
}

impl Entry {
    fn own(&self) -> bool {
        matches!(self.scope.as_str(), "local" | "worktree")
    }
}

fn scanned(cwd: &Path) -> Option<Vec<Entry>> {
    let mut scan = hardened(cwd);
    scan.args(["config", "--show-scope", "-z", "--get-regexp", NAMES_A_PROGRAM]);
    let never = AtomicBool::new(false);
    let bounds = Bounds { timeout: SCAN_WAIT, max_output: SCAN_MOST, stop: &never, input: None };
    let done = crate::bounded::run(&mut scan, bounds).ok()?;
    match done.ended {
        Ended::Exited(status) if status.success() => (done.stdout.len() < SCAN_MOST).then(|| entries(&done.stdout)),
        Ended::Exited(_) => Some(Vec::new()),
        Ended::Stopped | Ended::TimedOut => None,
    }
}

fn entries(listed: &str) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut pieces = listed.split('\0');
    while let (Some(scope), Some(told)) = (pieces.next(), pieces.next()) {
        let (key, value) = told.split_once('\n').unwrap_or((told, ""));
        found.push(Entry { scope: scope.to_owned(), key: key.to_owned(), value: value.to_owned() });
    }
    found
}

fn names(entries: &[Entry]) -> String {
    entries.iter().map(|entry| format!("{}\t{}\n", entry.scope, entry.key)).collect()
}

const OWN_PACKS: [&str; 2] = ["git-upload-pack", "git-receive-pack"];
const RUNS_A_PACK: [&str; 2] = ["file", "ssh"];
const PLAIN_MERGE: &str = "git merge-file --quiet %A %O %B";

fn plain_ssh(command: &str) -> bool {
    let odd = |letter: char| !letter.is_ascii_alphanumeric() && !" -_./~=:@".contains(letter);
    let mut words = command.split_whitespace();
    if command.contains(odd) || words.next() != Some("ssh") {
        return false;
    }
    while let Some(word) = words.next() {
        let given = words.next().unwrap_or_default();
        let fine = match word {
            "-i" => !given.is_empty() && !given.starts_with('-'),
            "-p" => given.parse::<u16>().is_ok(),
            "-o" => given == "IdentitiesOnly=yes" || given == "BatchMode=yes",
            _ => false,
        };
        if !fine {
            return false;
        }
    }
    true
}

fn plain_helper(helper: &str) -> bool {
    let letter = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    helper.is_empty() || (helper.bytes().all(letter) && !helper.starts_with('-'))
}

fn programs_in(entries: &[Entry]) -> Vec<Setting> {
    let mut settings = Vec::new();
    let mut set = |key: &str, value: &str| settings.push((key.to_owned(), value.to_owned()));
    for entry in entries.iter().filter(|entry| entry.own()) {
        let key = entry.key.as_str();
        let last = key.rsplit('.').next().unwrap_or_default();
        match (key, last) {
            ("core.sshcommand", _) if plain_ssh(&entry.value) => {}
            ("core.sshcommand", _) => {
                let outside = entries.iter().rfind(|found| !found.own() && found.key == key);
                set(key, outside.map_or("ssh", |found| found.value.as_str()));
            }
            ("core.gitproxy", _) => set("protocol.git.allow", "never"),
            ("core.askpass", _) => set(key, ""),
            ("core.alternaterefscommand", _) => set(key, "true"),
            (_, "uploadpack" | "receivepack") if OWN_PACKS.contains(&entry.value.as_str()) => {}
            (_, "uploadpack" | "receivepack") => {
                for transport in RUNS_A_PACK {
                    set(&format!("protocol.{transport}.allow"), "never");
                }
            }
            (_, "vcs") => set(key, ""),
            ("gc.recentobjectshook", _) => {
                set("gc.auto", "0");
                set("maintenance.auto", "false");
            }
            (_, "driver") => set(key, PLAIN_MERGE),
            _ => {}
        }
    }
    settings.extend(helpers_in(entries));
    settings
}

fn helpers_in(entries: &[Entry]) -> Vec<Setting> {
    let helpers: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.key.starts_with("credential.") && entry.key.ends_with(".helper"))
        .collect();
    let fine = |entry: &&Entry| !entry.own() || plain_helper(&entry.value) || lends(&entry.value);
    if helpers.iter().all(fine) {
        return Vec::new();
    }
    let kept = helpers.into_iter().filter(fine).map(|entry| (entry.key.clone(), entry.value.clone()));
    std::iter::once(("credential.helper".to_owned(), String::new())).chain(kept).collect()
}

fn drivers_in(listed: &str) -> BTreeSet<Driver> {
    listed
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(scope, _)| matches!(*scope, "local" | "worktree"))
        .filter_map(|(_, name)| {
            if name == "diff.external" {
                return Some(Driver { section: "diff", name: name.to_owned() });
            }
            if let Some(program) = SIGNING_PROGRAMS.iter().find(|program| program.eq_ignore_ascii_case(name)) {
                return Some(Driver { section: "gpg", name: (*program).to_owned() });
            }
            let rest = name.strip_prefix("filter.")?;
            let driver = DRIVER_COMMANDS.iter().find_map(|run| rest.strip_suffix(&format!(".{run}")));
            driver.map(|driver| Driver { section: "filter", name: driver.to_owned() })
        })
        .chain(listed.lines().filter_map(|line| {
            let (scope, name) = line.split_once('\t')?;
            let rest = name.strip_prefix("diff.").filter(|_| matches!(scope, "local" | "worktree"))?;
            let runs = DIFF_COMMANDS.iter().any(|run| rest.len() > run.len() + 1 && rest.ends_with(&format!(".{run}")));
            runs.then(|| Driver { section: "diff", name: name.to_owned() })
        }))
        .collect()
}

#[cfg(test)]
#[cfg(unix)]
#[path = "git_tests.rs"]
mod tests;
