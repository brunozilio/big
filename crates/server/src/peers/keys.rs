use std::time::{Duration, Instant};

use app::{SecretStore, Secrets};

const SECRET: &str = "servers";
const KEY: &str = "key";
const PREVIOUS: &str = "previous";
const AT: &str = "at";
const BYTES: usize = 32;
const DAY_MS: i64 = 86_400_000;
const MINUTE_MS: i64 = 60_000;
pub const READ_AGAIN: Duration = Duration::from_secs(60);
pub const DOUBTED_AGAIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turns {
    pub every_ms: Option<i64>,
    pub previous_ms: i64,
}

impl Turns {
    pub fn configured() -> Turns {
        let number = |text: &str| text.trim().parse::<i64>().ok().filter(|number| *number > 0);
        Turns {
            every_ms: number(brand::coordination::KEY_DAYS.get()).map(|days| days.saturating_mul(DAY_MS)),
            previous_ms: number(brand::coordination::KEY_PREVIOUS_MINUTES.get()).unwrap_or(10).saturating_mul(MINUTE_MS),
        }
    }

    fn due(self, at: i64, now: i64) -> bool {
        self.every_ms.is_some_and(|every| now.saturating_sub(at) >= every)
    }
}

#[derive(Debug, Clone)]
pub struct Keys {
    pub current: Vec<u8>,
    previous: Option<Vec<u8>>,
    at: i64,
    read: Instant,
}

impl Keys {
    #[cfg(test)]
    pub fn of(current: &[u8]) -> Keys {
        Keys { current: current.to_vec(), previous: None, at: 0, read: Instant::now() }
    }

    fn kept(secrets: &Secrets) -> Option<Keys> {
        let bytes = |name: &str| secrets.get(name).filter(|text| !text.is_empty()).map(|text| text.clone().into_bytes());
        let at = secrets.get(AT).and_then(|at| at.parse().ok()).unwrap_or(0);
        Some(Keys { current: bytes(KEY)?, previous: bytes(PREVIOUS), at, read: Instant::now() })
    }

    pub fn believed(&self, turns: Turns, now: i64) -> Vec<&[u8]> {
        let stands = now.saturating_sub(self.at) < turns.previous_ms;
        std::iter::once(&self.current).chain(self.previous.as_ref().filter(|_| stands)).map(Vec::as_slice).collect()
    }

    pub fn older_than(&self, age: Duration) -> bool {
        self.read.elapsed() >= age
    }
}

fn fresh() -> Result<String, String> {
    Ok(platform::crypto::hex(&platform::crypto::random(BYTES)?))
}

fn turned(kept: &mut Secrets, turns: Turns, now: i64) -> Result<(), String> {
    let at = kept.get(AT).and_then(|at| at.parse().ok()).unwrap_or(0);
    let known = kept.get(KEY).cloned();
    if known.is_some() && !turns.due(at, now) {
        return Ok(());
    }
    if let Some(known) = known {
        kept.insert(PREVIOUS.to_owned(), known);
    }
    kept.insert(KEY.to_owned(), fresh()?);
    kept.insert(AT.to_owned(), now.to_string());
    Ok(())
}

pub fn read(secrets: &dyn SecretStore, turns: Turns, now: i64) -> Result<Keys, String> {
    let id = app::secret_named(SECRET, "");
    if let Some(keys) = secrets.get(id)?.as_ref().and_then(Keys::kept)
        && !turns.due(keys.at, now)
    {
        return Ok(keys);
    }
    let mut keys = None;
    secrets.change(id, &mut |kept| {
        let kept = kept.get_or_insert_default();
        turned(kept, turns, now)?;
        keys = Keys::kept(kept);
        Ok(())
    })?;
    keys.ok_or_else(|| "the servers have no shared secret".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: Turns = Turns { every_ms: None, previous_ms: 600_000 };
    const DAILY: Turns = Turns { every_ms: Some(DAY_MS), previous_ms: 600_000 };

    #[test]
    fn the_secret_is_one_for_all_and_turns_once_when_it_is_due() {
        let secrets = app::InMemorySecretStore::default();
        let now = 1_800_000_000_000;
        let first = read(&secrets, NEVER, now).expect("made");
        assert_eq!(read(&secrets, NEVER, now + 9 * DAY_MS).expect("kept").current, first.current);
        assert_eq!(read(&secrets, DAILY, now + DAY_MS - 1).expect("not due").current, first.current);
        let later = now + DAY_MS;
        let second = read(&secrets, DAILY, later).expect("due");
        assert_ne!(second.current, first.current);
        assert_eq!(read(&secrets, DAILY, later + 1).expect("by another server").current, second.current);
        assert_eq!(second.believed(DAILY, later), [second.current.as_slice(), first.current.as_slice()]);
        assert_eq!(second.believed(DAILY, later + 600_000), [second.current.as_slice()], "the previous one ends");
        let third = read(&secrets, DAILY, later + DAY_MS).expect("due again");
        assert_eq!(third.believed(DAILY, later + DAY_MS), [third.current.as_slice(), second.current.as_slice()]);
    }
}
