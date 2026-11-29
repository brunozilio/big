use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::launch::RETRY;
use super::steps;

const CHECK: Duration = Duration::from_millis(100);

pub trait Fetch: Send + Sync {
    fn get(&self, url: &str) -> Result<(u16, Box<dyn std::io::Read + Send>), String>;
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
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub program: PathBuf,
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

pub fn plain(name: &str) -> bool {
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
        let state = match self.known(wanted) {
            Some(installation) if installation.running() => State::Installing,
            Some(installation) if installation.failed_within(self.retry) => {
                State::Failed(installation.reason().unwrap_or_default())
            }
            _ if program.is_file() => State::Installed,
            _ => State::Absent,
        };
        Ok(Status { state, program })
    }

    fn known(&self, wanted: &Wanted<'_>) -> Option<Arc<Installation>> {
        self.known.lock().ok()?.get(&format!("{}/{}", wanted.plugin, wanted.name)).cloned()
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
                None if program.is_file() => return Ok(Status { state: State::Installed, program }),
                None if !allowed => {
                    return Err(format!("installing {} was not approved for this call", wanted.name));
                }
                None => {
                    let installation = Arc::new(Installation::new());
                    known.insert(key.clone(), Arc::clone(&installation));
                    let begun = Begun { key: key.clone(), steps, home, program: program.clone() };
                    self.start(wanted.name, begun, Arc::clone(&installation));
                    installation
                }
            }
        };
        let state = installation.outcome(wanted.name, wait, stop);
        Ok(Status { state, program })
    }

    fn start(&self, name: &str, begun: Begun, installation: Arc<Installation>) {
        let fetch = Arc::clone(&self.fetch);
        let known = Arc::clone(&self.known);
        let unstarted = Arc::clone(&installation);
        let server = name.to_owned();
        let work = move || {
            let Begun { key, steps, home, program } = begun;
            let installing = || steps::install(&*fetch, &steps, &home, &program, &installation.stop);
            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(installing)) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(reason)) => Err(format!("Could not install {server}: {reason}")),
                Err(_) => Err(format!("Could not install {server}: the installer crashed.")),
            };
            if outcome.is_err() && installation.stop.load(Ordering::Relaxed) {
                forget(&known, &key, &installation);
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

impl Installation {
    fn new() -> Self {
        Self {
            progress: Mutex::new(Progress::Running),
            done: Condvar::new(),
            stop: AtomicBool::new(false),
            waiting: AtomicUsize::new(0),
        }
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
