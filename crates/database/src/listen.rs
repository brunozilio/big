use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use postgres::fallible_iterator::FallibleIterator;

use crate::postgres_db::Reach;
use crate::{Conn, Dialect, Error, Result, args};

const TICK: Duration = Duration::from_millis(500);
const AGAIN: Duration = Duration::from_secs(1);
const MOST_BYTES: usize = 7_900;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    Told(String),
    Again,
}

#[derive(Debug)]
pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take().filter(|thread| thread.thread().id() != std::thread::current().id()) {
            let _ = thread.join();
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

fn heard(reach: &Reach, channel: &str, stop: &AtomicBool, hear: &(dyn Fn(Heard) + Send + Sync)) -> Result<()> {
    let mut client = reach.open()?;
    let row = client.query_one("SELECT quote_ident(current_schema() || '_' || $1)", &[&channel])?;
    let name: String = row.try_get(0)?;
    client.batch_execute(&format!("LISTEN {name}"))?;
    hear(Heard::Again);
    while !stop.load(Ordering::SeqCst) {
        let mut told = Vec::new();
        {
            let mut waiting = client.notifications();
            let mut notes = waiting.timeout_iter(TICK);
            if let Some(note) = notes.next()? {
                told.push(note.payload().to_owned());
            }
        }
        {
            let mut waiting = client.notifications();
            let mut notes = waiting.iter();
            while let Some(note) = notes.next()? {
                told.push(note.payload().to_owned());
            }
        }
        told.into_iter().for_each(|text| hear(Heard::Told(text)));
        if client.is_closed() {
            return Err(Error::Setup("the listening connection closed".to_owned()));
        }
    }
    Ok(())
}

pub fn listen(reach: Reach, channel: &str, hear: Arc<dyn Fn(Heard) + Send + Sync>) -> Result<Listener> {
    let channel = plain(channel)?.to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        while !stopping.load(Ordering::SeqCst) {
            if heard(&reach, &channel, &stopping, hear.as_ref()).is_err() && !stopping.load(Ordering::SeqCst) {
                std::thread::sleep(AGAIN);
            }
        }
    });
    Ok(Listener { stop, thread: Some(thread) })
}
