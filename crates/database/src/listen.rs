use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use crate::wire::{Note, Reach, Wire};
use crate::{Conn, Dialect, Error, Result, args};

const TICK: Duration = Duration::from_millis(500);
const AGAIN: Duration = Duration::from_secs(1);
const MOST_BYTES: usize = 7_900;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    Told(String),
    Again,
}

pub type Hear = Arc<dyn Fn(Heard) + Send + Sync>;

#[derive(Clone)]
struct Ear {
    id: u64,
    channel: String,
    open: Arc<Mutex<bool>>,
    hear: Hear,
}

impl Ear {
    fn told(&self, heard: Heard) {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if *open {
            (self.hear)(heard);
        }
    }
}

#[derive(Default)]
struct Kept {
    next: u64,
    ears: Vec<Ear>,
    thread: Option<ThreadId>,
    connected: bool,
}

#[derive(Default)]
pub struct Ears(Mutex<Kept>);

impl std::fmt::Debug for Ears {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ears").field("ears", &self.kept().ears.len()).finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Listener {
    ears: Arc<Ears>,
    id: u64,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let (gone, thread) = {
            let mut kept = self.ears.kept();
            let at = kept.ears.iter().position(|ear| ear.id == self.id);
            (at.map(|at| kept.ears.remove(at)), kept.thread)
        };
        if let Some(ear) = gone.filter(|_| thread != Some(std::thread::current().id())) {
            *ear.open.lock().unwrap_or_else(PoisonError::into_inner) = false;
        }
    }
}

fn plain(channel: &str) -> Result<&str> {
    let fine = !channel.is_empty() && channel.len() < 60 && channel.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_');
    if fine { Ok(channel) } else { Err(Error::Setup(format!("{channel} is not a channel name"))) }
}

pub fn tell(conn: &mut dyn Conn, channel: &str, text: &str) -> Result<()> {
    plain(channel)?;
    if text.len() > MOST_BYTES {
        return Err(Error::Setup(format!("a message of {} bytes does not fit in a notification", text.len())));
    }
    if conn.dialect() == Dialect::Postgres {
        conn.execute("SELECT pg_notify(current_schema() || '_' || ?1, ?2)", args![channel, text])?;
    }
    Ok(())
}

struct Hearing {
    wire: Wire,
    heard: Instant,
    ping: Duration,
    named: BTreeMap<String, String>,
    started: Vec<u64>,
}

impl Hearing {
    fn begin(&mut self, ears: &[Ear]) -> Result<()> {
        for ear in ears {
            if !self.named.values().any(|channel| *channel == ear.channel) {
                let rows = self.wire.query(
                    "SELECT current_schema() || '_' || $1, quote_ident(current_schema() || '_' || $1)",
                    &[&ear.channel],
                )?;
                let row = rows.first().ok_or_else(|| Error::decode("a channel has no name"))?;
                let (name, quoted): (String, String) = (row.try_get(0)?, row.try_get(1)?);
                self.wire.batch(&format!("LISTEN {quoted}"))?;
                self.named.insert(name, ear.channel.clone());
            }
            if !self.started.contains(&ear.id) {
                self.started.push(ear.id);
                ear.told(Heard::Again);
            }
        }
        Ok(())
    }

    fn told(&mut self) -> Result<Vec<Note>> {
        let told = self.wire.notes(TICK)?;
        if !told.is_empty() {
            self.heard = Instant::now();
        } else if self.heard.elapsed() >= self.ping {
            if !self.wire.alive() {
                return Err(Error::Setup("the listening connection does not answer".to_owned()));
            }
            self.heard = Instant::now();
        }
        Ok(told)
    }
}

impl Ears {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn connections(&self) -> usize {
        usize::from(self.kept().connected)
    }

    fn still(&self) -> Option<Vec<Ear>> {
        let mut kept = self.kept();
        if kept.ears.is_empty() {
            kept.thread = None;
            return None;
        }
        Some(kept.ears.clone())
    }

    fn heard(&self, reach: &Reach) -> Result<()> {
        let (wire, ping) = (reach.open()?, reach.limits.ping);
        let mut hearing = Hearing { wire, heard: Instant::now(), ping, named: BTreeMap::new(), started: Vec::new() };
        self.kept().connected = true;
        loop {
            let ears = self.kept().ears.clone();
            if ears.is_empty() {
                return Ok(());
            }
            hearing.begin(&ears)?;
            let told = hearing.told()?;
            if !told.is_empty() {
                let ears = self.kept().ears.clone();
                for Note { channel: name, text } in told {
                    let Some(channel) = hearing.named.get(&name) else { continue };
                    for ear in ears.iter().filter(|ear| ear.channel == *channel && hearing.started.contains(&ear.id)) {
                        ear.told(Heard::Told(text.clone()));
                    }
                }
            }
            if hearing.wire.is_closed() {
                return Err(Error::Setup("the listening connection closed".to_owned()));
            }
        }
    }

    fn run(&self, reach: &Reach) {
        while self.still().is_some() {
            let heard = self.heard(reach);
            self.kept().connected = false;
            if heard.is_err() {
                std::thread::sleep(AGAIN);
            }
        }
    }
}

pub fn listen(ears: &Arc<Ears>, reach: Reach, channel: &str, hear: Hear) -> Result<Listener> {
    let channel = plain(channel)?.to_owned();
    let mut kept = ears.kept();
    kept.next += 1;
    let id = kept.next;
    kept.ears.push(Ear { id, channel, open: Arc::new(Mutex::new(true)), hear });
    if kept.thread.is_none() {
        let running = Arc::clone(ears);
        let started = std::thread::Builder::new().name("database-listener".into()).spawn(move || running.run(&reach));
        match started {
            Ok(thread) => kept.thread = Some(thread.thread().id()),
            Err(error) => {
                kept.ears.retain(|ear| ear.id != id);
                return Err(Error::Setup(error.to_string()));
            }
        }
    }
    drop(kept);
    Ok(Listener { ears: Arc::clone(ears), id })
}
