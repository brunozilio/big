use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use platform::git::Drivers;
use platform::{Bounds, Child, Ended};

use crate::{Problem, Result};

const MOST_OUTPUT: usize = 64 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(20);
const SAID: u64 = 16 * 1024;

fn patience() -> Duration {
    brand::workspaces::GIT_SECONDS.seconds(1..=86_400, 600)
}

#[derive(Debug, Clone)]
pub(crate) struct Git {
    dir: PathBuf,
    drivers: Arc<OnceLock<Drivers>>,
    environment: Vec<(&'static str, OsString)>,
}

impl Git {
    pub fn at(dir: &Path) -> Git {
        Git { dir: dir.to_path_buf(), drivers: Arc::default(), environment: Vec::new() }
    }

    pub fn of_shadow(dir: &Path) -> Git {
        Git { dir: dir.to_path_buf(), drivers: Arc::new(OnceLock::from(Drivers::none())), environment: Vec::new() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn with(mut self, name: &'static str, value: impl AsRef<OsStr>) -> Git {
        self.environment.push((name, value.as_ref().to_owned()));
        self
    }

    pub fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = platform::git::command_without(&self.dir, self.drivers.get_or_init(|| Drivers::of(&self.dir)));
        command.args(args).envs(self.environment.iter().map(|(name, value)| (name, value)));
        command
    }

    pub fn bytes<S: AsRef<OsStr>>(&self, args: &[S], input: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let stop = AtomicBool::new(false);
        let bounds = Bounds { timeout: patience(), max_output: MOST_OUTPUT, stop: &stop, input };
        let done = platform::bounded::run_raw(&mut self.command(args), bounds)?;
        match done.ended {
            Ended::Exited(status) if status.success() && done.stdout.len() < MOST_OUTPUT => Ok(done.stdout),
            Ended::Exited(status) if status.success() => {
                Err(Problem::Refused(format!("git {} lists more than can be kept", shown(args))))
            }
            Ended::Exited(_) => Err(failed(args, &done.stderr)),
            Ended::Stopped | Ended::TimedOut => Err(Problem::TookLong(shown(args))),
        }
    }

    pub fn text<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(args, None)?).trim().to_owned())
    }

    pub fn maybe<S: AsRef<OsStr>>(&self, args: &[S]) -> Option<String> {
        self.text(args).ok().filter(|text| !text.is_empty())
    }

    pub fn fed<S: AsRef<OsStr>>(&self, args: &[S], input: Vec<u8>) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(args, Some(input))?).trim().to_owned())
    }

    pub fn written_to<S: AsRef<OsStr>>(&self, args: &[S], input: Vec<u8>, file: &File, most: u64) -> Result<u64> {
        let mut command = self.command(args);
        command.stdin(Stdio::piped()).stdout(file.try_clone()?).stderr(Stdio::piped());
        let child = Child::spawn(&mut command)?;
        let told = fed_to(&child, input);
        let stderr = child.take_stderr();
        let said = platform::named::spawn("git-said", move || {
            let mut said = Vec::new();
            if let Some(stderr) = stderr {
                let _ = stderr.take(SAID).read_to_end(&mut said);
            }
            said
        });
        let (started, patience) = (Instant::now(), patience());
        let status = loop {
            if let Some(status) = child.try_wait() {
                break status;
            }
            let written = file.metadata()?.len();
            if written > most || started.elapsed() > patience {
                child.kill();
                return Err(if written > most {
                    Problem::TooBig { bytes: written, most }
                } else {
                    Problem::TookLong(shown(args))
                });
            }
            std::thread::sleep(POLL);
        };
        let _ = told.join();
        if !status.success() {
            return Err(failed(args, &said.join().unwrap_or_default()));
        }
        let written = file.metadata()?.len();
        if written > most { Err(Problem::TooBig { bytes: written, most }) } else { Ok(written) }
    }

    pub fn read_from<S: AsRef<OsStr>>(&self, args: &[S], file: File) -> Result<()> {
        let mut command = self.command(args);
        command.stdin(file).stdout(Stdio::null()).stderr(Stdio::piped());
        let child = Child::spawn(&mut command)?;
        let stderr = child.take_stderr();
        let said = platform::named::spawn("git-said", move || {
            let mut said = Vec::new();
            if let Some(stderr) = stderr {
                let _ = stderr.take(SAID).read_to_end(&mut said);
            }
            said
        });
        let Some(status) = child.wait_until(Instant::now() + patience()) else {
            child.kill();
            return Err(Problem::TookLong(shown(args)));
        };
        if status.success() { Ok(()) } else { Err(failed(args, &said.join().unwrap_or_default())) }
    }
}

fn fed_to(child: &Child, input: Vec<u8>) -> std::thread::JoinHandle<()> {
    let stdin = child.take_stdin();
    platform::named::spawn("git-fed", move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input);
        }
    })
}

fn shown<S: AsRef<OsStr>>(args: &[S]) -> String {
    let words: Vec<String> = args.iter().take(3).map(|word| word.as_ref().to_string_lossy().into_owned()).collect();
    words.join(" ")
}

fn failed<S: AsRef<OsStr>>(args: &[S], stderr: &[u8]) -> Problem {
    Problem::Git { asked: shown(args), said: String::from_utf8_lossy(stderr).trim().to_owned() }
}

pub(crate) fn pieces(listed: &[u8]) -> impl Iterator<Item = &[u8]> {
    listed.split(|byte| *byte == 0).filter(|piece| !piece.is_empty())
}

pub(crate) fn joined<'a>(all: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut text = Vec::new();
    for one in all {
        text.extend_from_slice(one);
        text.push(0);
    }
    text
}

#[cfg(unix)]
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt as _;
    PathBuf::from(OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

pub fn is_repository(folder: &Path) -> bool {
    if !folder.join(".git").exists() {
        return false;
    }
    let git = Git::at(folder);
    let top = git.maybe(&["rev-parse", "--show-toplevel"]).and_then(|top| Path::new(&top).canonicalize().ok());
    top.is_some_and(|top| folder.canonicalize().is_ok_and(|folder| folder == top))
}
