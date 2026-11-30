use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::install::Fetch;
use super::steps::Watched;

const CHUNK: usize = 256 * 1024;
const STOPPED: &str = "it was stopped";

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    pub attempts: u32,
    pub first: Duration,
    pub most: Duration,
    pub quiet: Duration,
}

pub(crate) const PACE: Pace = Pace {
    attempts: 8,
    first: Duration::from_secs(1),
    most: Duration::from_secs(60),
    quiet: Duration::from_secs(60),
};

impl Pace {
    fn pause(&self, failures: u32) -> Duration {
        let doubled = 2_u32.saturating_pow(failures.saturating_sub(1));
        self.first.saturating_mul(doubled).min(self.most)
    }
}

pub(crate) struct Asked<'a> {
    pub url: &'a str,
    pub sha256: &'a str,
    pub headers: &'a [(String, String)],
    pub bytes: Option<u64>,
}

#[derive(Debug)]
enum Failed {
    Passing(String),
    Lasting(String),
}

pub(crate) fn whole(fetch: &dyn Fetch, asked: &Asked<'_>, watched: &Watched<'_>) -> Result<PathBuf, String> {
    let named = !asked.sha256.is_empty() && asked.sha256.chars().all(|letter| letter.is_ascii_alphanumeric());
    if !named {
        return Err(format!("{:?} is not a checksum", asked.sha256));
    }
    std::fs::create_dir_all(watched.kept).map_err(|error| format!("cannot create {}: {error}", watched.kept.display()))?;
    let path = watched.kept.join(asked.sha256);
    let mut partial = Partial::open(&path, watched).map_err(|error| format!("cannot save the download: {error}"))?;
    let mut failures = 0;
    while !partial.matches(asked.sha256) {
        let before = partial.length;
        let Err(failed) = partial.fill(fetch, asked, watched) else { return partial.checked(asked).map(|()| path) };
        let reason = match failed {
            Failed::Lasting(reason) => return Err(reason),
            Failed::Passing(reason) => reason,
        };
        if watched.stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        failures = if partial.length > before { 1 } else { failures + 1 };
        if failures >= watched.pace.attempts {
            return Err(reason);
        }
        let at = partial.length;
        tracing::warn!(url = plain(asked.url), reason, at, failures, "a download was cut and continues from where it stopped");
        wait(watched.pace.pause(failures), watched.stop);
    }
    Ok(path)
}

fn plain(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn wait(pause: Duration, stop: &AtomicBool) {
    let until = Instant::now() + pause;
    while Instant::now() < until && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(50)));
    }
}

struct Partial<'a> {
    path: &'a Path,
    file: File,
    hash: Sha256,
    length: u64,
}

impl<'a> Partial<'a> {
    fn open(path: &'a Path, watched: &Watched<'_>) -> io::Result<Self> {
        let mut file = OpenOptions::new().read(true).append(true).create(true).open(path)?;
        let mut hash = Sha256::new();
        let mut chunk = vec![0; CHUNK];
        let mut length = 0;
        loop {
            let read = file.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            if watched.stop.load(Ordering::Relaxed) {
                return Err(io::Error::other(STOPPED));
            }
            hash.update(&chunk[..read]);
            length += read as u64;
            watched.received.fetch_add(read as u64, Ordering::Relaxed);
        }
        Ok(Self { path, file, hash, length })
    }

    fn found(&self) -> String {
        format!("{:x}", self.hash.clone().finalize())
    }

    fn matches(&self, sha256: &str) -> bool {
        self.length > 0 && self.found() == sha256
    }

    fn checked(&self, asked: &Asked<'_>) -> Result<(), String> {
        let found = self.found();
        if found == asked.sha256 {
            return Ok(());
        }
        let _ = std::fs::remove_file(self.path);
        Err(format!("{}: its checksum is {found}, not the expected {}; nothing was installed", asked.url, asked.sha256))
    }

    fn restart(&mut self, received: &AtomicU64) -> io::Result<()> {
        self.file.set_len(0)?;
        received.fetch_sub(self.length, Ordering::Relaxed);
        self.hash = Sha256::new();
        self.length = 0;
        Ok(())
    }

    fn fill(&mut self, fetch: &dyn Fetch, asked: &Asked<'_>, watched: &Watched<'_>) -> Result<(), Failed> {
        let save = |error: io::Error| Failed::Lasting(format!("cannot save the download: {error}"));
        if asked.bytes.is_some_and(|bytes| self.length >= bytes) {
            self.restart(watched.received).map_err(save)?;
        }
        let mut headers = asked.headers.to_vec();
        if self.length > 0 {
            headers.push(("range".into(), format!("bytes={}-", self.length)));
        }
        let (status, body) = fetch.get(asked.url, &headers).map_err(Failed::Passing)?;
        let answered = || format!("{} answered {status}", plain(asked.url));
        match status {
            206 if self.length > 0 => {}
            200 => self.restart(watched.received).map_err(save)?,
            416 if self.length > 0 => {
                self.restart(watched.received).map_err(save)?;
                return Err(Failed::Passing(answered()));
            }
            408 | 425 | 429 | 500..=599 => return Err(Failed::Passing(answered())),
            _ => return Err(Failed::Lasting(answered())),
        }
        self.receive(Patient { inner: Stoppable { inner: body, stop: watched.stop }, quiet: watched.pace.quiet }, asked, watched)
    }

    fn receive(&mut self, mut body: impl Read, asked: &Asked<'_>, watched: &Watched<'_>) -> Result<(), Failed> {
        let mut chunk = vec![0; CHUNK];
        loop {
            let read = match body.read(&mut chunk) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Failed::Passing(format!("{}: {error}", plain(asked.url)))),
            };
            if read == 0 {
                break;
            }
            self.file
                .write_all(&chunk[..read])
                .map_err(|error| Failed::Lasting(format!("cannot save the download: {error}")))?;
            self.hash.update(&chunk[..read]);
            self.length += read as u64;
            watched.received.fetch_add(read as u64, Ordering::Relaxed);
        }
        match asked.bytes {
            Some(bytes) if self.length < bytes => {
                Err(Failed::Passing(format!("{} ended at {} of {bytes} bytes", plain(asked.url), self.length)))
            }
            _ => Ok(()),
        }
    }
}

struct Stoppable<'a, R> {
    inner: R,
    stop: &'a AtomicBool,
}

impl<R: Read> Read for Stoppable<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::other(STOPPED));
        }
        self.inner.read(buf)
    }
}

struct Patient<R> {
    inner: R,
    quiet: Duration,
}

impl<R: Read> Read for Patient<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let started = Instant::now();
        loop {
            match self.inner.read(buf) {
                Err(error) if error.kind() == io::ErrorKind::TimedOut && started.elapsed() < self.quiet => {}
                other => return other,
            }
        }
    }
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
