use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::download::PACE;
use super::keep::{self, Held, Kept};
use super::launch::RETRY;
use super::steps;

const PRIVATE: &str = ".private";
const CHECK: Duration = Duration::from_millis(100);

pub trait Fetch: Send + Sync {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<(u16, Box<dyn std::io::Read + Send>), String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Archive {
    Gzip,
    Zip,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Step {
    Download {
        url: String,
        sha256: String,
        archive: Archive,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        headers: Vec<(String, String)>,
        #[serde(default)]
        bytes: Option<u64>,
    },
    Run {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Installed,
    Installing,
    Failed(String),
    Paused(Option<String>),
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub program: PathBuf,
    pub received: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub state: State,
    pub received: u64,
    pub total: Option<u64>,
    pub files: Vec<(String, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted<'a> {
    pub plugin: &'a str,
    pub name: &'a str,
    pub program: &'a str,
}

enum Progress {
    Running,
    Done { outcome: Result<(), String>, at: Instant },
}

struct Installation {
    progress: Mutex<Progress>,
    done: Condvar,
    stop: AtomicBool,
    waiting: AtomicUsize,
    received: AtomicU64,
    total: Option<u64>,
    unwanted: AtomicBool,
}

type Known = Arc<Mutex<HashMap<String, Arc<Installation>>>>;

pub struct Installs {
    root: PathBuf,
    fetch: Arc<dyn Fetch>,
    known: Known,
    retry: Duration,
}

impl std::fmt::Debug for Installs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installs").field("root", &self.root).finish_non_exhaustive()
    }
}

pub fn stated(state: &State) -> serde_json::Value {
    match state {
        State::Installed => serde_json::json!({ "state": "installed" }),
        State::Installing => serde_json::json!({ "state": "installing" }),
        State::Failed(reason) => serde_json::json!({ "state": "failed", "reason": reason }),
        State::Paused(reason) => serde_json::json!({ "state": "paused", "reason": reason }),
        State::Absent => serde_json::json!({ "state": "absent" }),
    }
}

pub fn plain(name: &str) -> bool {
    if name == PRIVATE || name == super::saved::FOLDER {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(std::path::Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains(['\\', ':'])
}

pub fn relative(program: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = program.split('/').collect();
    let fine = |part: &&str| !part.is_empty() && *part != "." && *part != ".." && !part.contains(['\\', ':']);
    parts.iter().all(fine).then(|| parts.iter().collect())
}

impl Installs {
    pub fn new(root: PathBuf, fetch: Arc<dyn Fetch>) -> Self {
        Self { root, fetch, known: Arc::default(), retry: RETRY }
    }

    #[must_use]
    pub fn retrying_after(mut self, retry: Duration) -> Self {
        self.retry = retry;
        self
    }

    pub fn again(&self, plugin: &str, name: &str) {
        let Ok(mut known) = self.known.lock() else { return };
        let key = format!("{plugin}/{name}");
        if known.get(&key).is_some_and(|installation| installation.failed_at().is_some()) {
            known.remove(&key);
        }
    }

    pub fn folder(&self, plugin: &str) -> Result<PathBuf, String> {
        if !plain(plugin) {
            return Err(format!("{plugin:?} is not a plugin's name"));
        }
        let folder = self.root.join(plugin);
        std::fs::create_dir_all(&folder).map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
        if let Err(error) = platform::confine::open_to_all(&folder) {
            tracing::warn!(%error, "a plugin's data stays closed to the agents");
        }
        Ok(folder)
    }

    pub fn private(&self, plugin: &str, name: &str) -> Result<PathBuf, String> {
        let folder = self.private_home(plugin, name)?;
        let failed = |error: std::io::Error| format!("cannot create {}: {error}", folder.display());
        std::fs::create_dir_all(&folder).map_err(failed)?;
        for at in [&self.root.join(PRIVATE), &folder] {
            platform::make_private_dir(at).map_err(failed)?;
        }
        Ok(folder)
    }

    pub(crate) fn keeper(&self, plugin: &str) -> Result<(Arc<dyn super::saved::Keeper>, String), String> {
        if !plain(plugin) {
            return Err(format!("{plugin:?} is not a plugin's name"));
        }
        let layer = self.root.file_name().unwrap_or_default().to_string_lossy();
        Ok((super::saved::keeper(&self.root), format!("{layer}.{plugin}")))
    }

    fn private_home(&self, plugin: &str, name: &str) -> Result<PathBuf, String> {
        if !plain(plugin) || !plain(name) {
            return Err(format!("{plugin}/{name} is not an install's name"));
        }
        Ok(self.root.join(PRIVATE).join(plugin).join(name))
    }

    fn home(&self, wanted: &Wanted<'_>) -> Result<(PathBuf, PathBuf), String> {
        if !plain(wanted.plugin) || !plain(wanted.name) {
            return Err(format!("{}/{} is not an install's name", wanted.plugin, wanted.name));
        }
        let program = relative(wanted.program)
            .ok_or_else(|| format!("{:?} is not a program inside the install", wanted.program))?;
        let home = self.root.join(wanted.plugin).join(wanted.name);
        let program = home.join(program);
        Ok((home, program))
    }

    pub fn exists(&self, plugin: &str, file: &str) -> bool {
        plain(plugin) && relative(file).is_some_and(|file| self.root.join(plugin).join(file).exists())
    }

    pub fn running(&self, plugin: &str, name: &str) -> bool {
        let Ok(known) = self.known.lock() else { return false };
        known.get(&format!("{plugin}/{name}")).is_some_and(|installation| installation.running())
    }

    pub fn status(&self, wanted: &Wanted<'_>) -> Result<Status, String> {
        let (_, program) = self.home(wanted)?;
        let known = self.known_as(wanted.plugin, wanted.name);
        let state = self.state_of(known.as_deref(), program.is_file());
        let (received, total) = known.map_or((0, None), |installation| installation.amounts());
        Ok(Status { state, program, received, total })
    }

    fn state_of(&self, known: Option<&Installation>, there: bool) -> State {
        match known {
            Some(installation) if installation.running() => State::Installing,
            Some(installation) if installation.failed_within(self.retry) => {
                State::Failed(installation.reason().unwrap_or_default())
            }
            _ if there => State::Installed,
            _ => State::Absent,
        }
    }

    fn known_as(&self, plugin: &str, name: &str) -> Option<Arc<Installation>> {
        self.known.lock().ok()?.get(&format!("{plugin}/{name}")).cloned()
    }

    pub fn list(&self, plugin: &str) -> Result<Vec<Listed>, String> {
        if !plain(plugin) {
            return Err(format!("{plugin:?} is not a plugin's name"));
        }
        let folder = self.root.join(plugin);
        let prefix = format!("{plugin}/");
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("cannot read {}: {error}", folder.display())),
        };
        let mut names: Vec<String> = entries
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter_map(|name| match keep::name_of(&name) {
                Some(kept) => Some(kept.to_owned()),
                None => (!name.starts_with('.')).then_some(name),
            })
            .collect();
        let known = self.known.lock().map_err(|_| "the installs are unavailable")?;
        names.extend(known.keys().filter_map(|key| key.strip_prefix(&prefix)).map(str::to_owned));
        drop(known);
        names.sort();
        names.dedup();
        Ok(names.into_iter().map(|name| self.listed(&folder, plugin, name)).collect())
    }

    fn listed(&self, folder: &Path, plugin: &str, name: String) -> Listed {
        let home = folder.join(&name);
        let mut files = Vec::new();
        steps::files_in(&home, &home, &mut files);
        let known = self.known_as(plugin, &name);
        let state = self.state_of(known.as_deref(), home.is_dir());
        let (received, total) = known.map_or((0, None), |installation| installation.amounts());
        let kept = (state == State::Absent).then(|| keep::found(&keep::folder(&home))).flatten();
        let (state, received, total) = match kept {
            Some(Kept { busy: true, received, total, .. }) => (State::Installing, received, total),
            Some(Kept { reason, received, total, .. }) => (State::Paused(reason), received, total),
            None => (state, received, total),
        };
        Listed { name, state, received, total, files }
    }

    pub fn remove(&self, plugin: &str, name: &str) -> Result<(), String> {
        if !plain(plugin) || !plain(name) {
            return Err(format!("{plugin}/{name} is not an install's name"));
        }
        let removed = self.known.lock().map_err(|_| "the installs are unavailable")?.remove(&format!("{plugin}/{name}"));
        let home = self.root.join(plugin).join(name);
        if let Some(installation) = removed.filter(|installation| installation.running()) {
            installation.unwanted.store(true, Ordering::Relaxed);
            installation.stop.store(true, Ordering::Relaxed);
        } else {
            keep::discard(&keep::folder(&home))?;
        }
        keep::discard(&self.private_home(plugin, name)?)?;
        match std::fs::remove_dir_all(&home) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("cannot remove {}: {error}", home.display()))
            }
            _ => Ok(()),
        }
    }

    pub fn run(
        &self,
        wanted: &Wanted<'_>,
        steps: Vec<Step>,
        allowed: bool,
        wait: Duration,
        stop: &AtomicBool,
    ) -> Result<Status, String> {
        let (home, program) = self.home(wanted)?;
        let installation = {
            let mut known = self.known.lock().map_err(|_| "the installs are unavailable")?;
            let key = format!("{}/{}", wanted.plugin, wanted.name);
            match known.get(&key).filter(|installation| !installation.may_be_retried(self.retry)) {
                Some(installation) => Arc::clone(installation),
                None if program.is_file() => {
                    return Ok(Status { state: State::Installed, program, received: 0, total: None });
                }
                None if !allowed => {
                    return Err(format!("installing {} was not approved for this call", wanted.name));
                }
                None => {
                    let installation = Arc::new(Installation::new(declared_bytes(&steps)));
                    known.insert(key.clone(), Arc::clone(&installation));
                    let begun = Begun { key: key.clone(), steps, home, program: program.clone() };
                    self.start(wanted.name, begun, Arc::clone(&installation));
                    installation
                }
            }
        };
        let state = installation.outcome(wanted.name, wait, stop);
        let (received, total) = installation.amounts();
        Ok(Status { state, program, received, total })
    }

    fn start(&self, name: &str, begun: Begun, installation: Arc<Installation>) {
        let fetch = Arc::clone(&self.fetch);
        let known = Arc::clone(&self.known);
        let unstarted = Arc::clone(&installation);
        let server = name.to_owned();
        let work = move || {
            let Begun { key, steps, home, program } = begun;
            let kept = keep::folder(&home);
            let installing = || {
                let held = Held::take(&kept, installation.total)?;
                let watched = steps::Watched { stop: &installation.stop, received: &installation.received, kept: &kept, pace: PACE };
                let installed = steps::install(&*fetch, &steps, &home, &program, &watched);
                held.ended(installed.as_ref().err().filter(|_| !installation.stop.load(Ordering::Relaxed)));
                installed
            };
            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(installing)) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(reason)) => Err(format!("Could not install {server}: {reason}")),
                Err(_) => Err(format!("Could not install {server}: the installer crashed.")),
            };
            let unwanted = installation.unwanted.load(Ordering::Relaxed);
            let over = outcome.is_ok() || unwanted;
            if let Err(error) = if over { keep::discard(&kept) } else { Ok(()) } {
                tracing::warn!(install = key, error, "what an install downloaded was left behind");
            }
            if outcome.is_ok() && unwanted {
                let _ = std::fs::remove_dir_all(&home);
            }
            if outcome.is_err() && installation.stop.load(Ordering::Relaxed) {
                forget(&known, &key, &installation);
            } else if let Err(reason) = &outcome {
                tracing::warn!(install = key, reason, "an install failed");
            }
            installation.finish(outcome);
        };
        let thread = format!("{}-install", brand::COMMAND);
        if let Err(error) = std::thread::Builder::new().name(thread).spawn(work) {
            unstarted.finish(Err(format!("Could not start installing {name}: {error}")));
        }
    }

    pub fn sweep(&self, now: Instant, kept: Duration) {
        let Ok(mut known) = self.known.lock() else { return };
        known.retain(|_, installation| match installation.progress.lock().as_deref() {
            Ok(Progress::Done { at, .. }) => now.saturating_duration_since(*at) < kept,
            _ => true,
        });
    }
}

struct Begun {
    key: String,
    steps: Vec<Step>,
    home: PathBuf,
    program: PathBuf,
}

fn forget(known: &Known, key: &str, installation: &Arc<Installation>) {
    if let Ok(mut known) = known.lock()
        && known.get(key).is_some_and(|kept| Arc::ptr_eq(kept, installation))
    {
        known.remove(key);
    }
}

fn declared_bytes(steps: &[Step]) -> Option<u64> {
    let declared: Vec<u64> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Download { bytes, .. } => *bytes,
            Step::Run { .. } => None,
        })
        .collect();
    (!declared.is_empty()).then(|| declared.iter().sum())
}

impl Installation {
    fn new(total: Option<u64>) -> Self {
        Self {
            progress: Mutex::new(Progress::Running),
            done: Condvar::new(),
            stop: AtomicBool::new(false),
            waiting: AtomicUsize::new(0),
            received: AtomicU64::new(0),
            total,
            unwanted: AtomicBool::new(false),
        }
    }

    fn amounts(&self) -> (u64, Option<u64>) {
        (self.received.load(Ordering::Relaxed), self.total)
    }

    fn finish(&self, outcome: Result<(), String>) {
        if let Ok(mut progress) = self.progress.lock() {
            *progress = Progress::Done { outcome, at: Instant::now() };
        }
        self.done.notify_all();
    }

    fn running(&self) -> bool {
        self.progress.lock().is_ok_and(|progress| matches!(*progress, Progress::Running))
    }

    fn reason(&self) -> Option<String> {
        match &*self.progress.lock().ok()? {
            Progress::Done { outcome: Err(reason), .. } => Some(reason.clone()),
            _ => None,
        }
    }

    fn failed_at(&self) -> Option<Instant> {
        match &*self.progress.lock().ok()? {
            Progress::Done { outcome: Err(_), at } => Some(*at),
            _ => None,
        }
    }

    fn failed_within(&self, retry: Duration) -> bool {
        self.failed_at().is_some_and(|at| at.elapsed() < retry)
    }

    fn may_be_retried(&self, retry: Duration) -> bool {
        self.failed_at().is_some_and(|at| at.elapsed() >= retry)
    }

    fn outcome(&self, name: &str, wait: Duration, stop: &AtomicBool) -> State {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + wait;
        let awaited = self.awaited(deadline, stop);
        let last = self.waiting.fetch_sub(1, Ordering::SeqCst) == 1;
        match awaited {
            Some(Ok(())) => State::Installed,
            Some(Err(reason)) => State::Failed(reason),
            None if stop.load(Ordering::Relaxed) => {
                if last {
                    self.stop.store(true, Ordering::Relaxed);
                }
                State::Failed(format!("Stopped while {name} was installing."))
            }
            None => State::Installing,
        }
    }

    fn awaited(&self, deadline: Instant, stop: &AtomicBool) -> Option<Result<(), String>> {
        let mut progress = self.progress.lock().ok()?;
        loop {
            if let Progress::Done { outcome, .. } = &*progress {
                return Some(outcome.clone());
            }
            if stop.load(Ordering::Relaxed) || Instant::now() >= deadline {
                return None;
            }
            let left = deadline.saturating_duration_since(Instant::now()).min(CHECK);
            progress = self.done.wait_timeout(progress, left).ok()?.0;
        }
    }
}
