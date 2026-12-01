use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use platform::sync::Locked;

use domain::said::Said;
use domain::schedule::{MOST, Scheduled};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::tools::kept::HostSpoken;

fn lock() -> std::sync::MutexGuard<'static, HashMap<u64, Vec<Scheduled>>> {
    static ALL: OnceLock<Mutex<HashMap<u64, Vec<Scheduled>>>> = OnceLock::new();
    ALL.get_or_init(Mutex::default).locked()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    #[error("At most {MOST} wakeups can be scheduled.")]
    Full,
}

impl From<ScheduleError> for String {
    fn from(error: ScheduleError) -> Self {
        error.to_string()
    }
}

pub fn add(client: u64, prompt: &str, at: i64) -> Result<Scheduled, ScheduleError> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("wakeup_{}", NEXT.fetch_add(1, Ordering::Relaxed));
    put(client, Scheduled { id, prompt: prompt.to_owned(), next: at })
}

fn put(client: u64, scheduled: Scheduled) -> Result<Scheduled, ScheduleError> {
    let mut all = lock();
    let mine = all.entry(client).or_default();
    if mine.len() >= MOST {
        return Err(ScheduleError::Full);
    }
    mine.push(scheduled.clone());
    Ok(scheduled)
}

pub fn add_kept(
    client: u64,
    (spoken, session): (&HostSpoken, &str),
    prompt: &str,
    at: i64,
) -> Result<Scheduled, String> {
    let said = Said { id: format!("wakeup_{}", uuid::Uuid::new_v4().simple()), text: prompt.to_owned(), due: Some(at) };
    let scheduled = put(client, Scheduled { id: said.id.clone(), prompt: said.told(), next: at })?;
    if let Err(error) = spoken.0.keep(session, &said) {
        forget(client, &said.id);
        return Err(error);
    }
    Ok(scheduled)
}

pub fn restore(client: u64, said: &Said) {
    let mut all = lock();
    let mine = all.entry(client).or_default();
    if !mine.iter().any(|known| known.id == said.id) {
        mine.push(Scheduled { id: said.id.clone(), prompt: said.told(), next: said.due.unwrap_or_default() });
    }
}

pub fn forget(client: u64, id: &str) {
    if let Some(mine) = lock().get_mut(&client) {
        mine.retain(|known| known.id != id);
    }
}

pub fn list(client: u64) -> Vec<Scheduled> {
    let mut listed: Vec<Scheduled> = lock().get(&client).cloned().unwrap_or_default();
    listed.sort_by_key(|scheduled| scheduled.next);
    listed
}

pub fn take_due(client: u64, now: i64) -> Vec<Scheduled> {
    let mut all = lock();
    let Some(mine) = all.get_mut(&client) else { return Vec::new() };
    let (due, later) = std::mem::take(mine).into_iter().partition(|scheduled| scheduled.next <= now);
    *mine = later;
    due
}

pub fn forget_client(client: u64) {
    lock().remove(&client);
}

pub fn now() -> i64 {
    Timestamp::now().as_second()
}

fn minute_in(zone: &TimeZone, secs: i64) -> Option<String> {
    let at = Timestamp::from_second(secs).ok()?.to_zoned(zone.clone());
    Some(at.strftime("%Y-%m-%d %H:%M").to_string())
}

pub fn local_minute(secs: i64) -> String {
    minute_in(&TimeZone::system(), secs).unwrap_or_default()
}

#[cfg(test)]
mod tests;
