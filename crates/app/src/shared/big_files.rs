use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objects::{Key, Objects, Put};
use platform::crypto::{hex, sha256};

pub(crate) const SPACE: &str = "agent-memory";
const PAGE: u32 = 1000;
const SETTLED: Duration = Duration::from_secs(60 * 60);
const MEGABYTE: u64 = 1024 * 1024;

type Place = Box<dyn Fn() -> Option<Objects> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub inline: u64,
    pub file: u64,
    pub folder: u64,
}

impl Limits {
    pub(crate) const INLINE: Limits = Limits { inline: MEGABYTE, file: MEGABYTE, folder: 0 };

    fn configured() -> Limits {
        let bytes = |text: &str| text.trim().parse::<u64>().unwrap_or_default().saturating_mul(MEGABYTE);
        let file = bytes(brand::agent::MEMORY_FILE_MB.get()).max(MEGABYTE);
        Limits { inline: MEGABYTE, file, folder: bytes(brand::agent::MEMORY_FOLDER_MB.get()) }
    }
}

pub(crate) struct BigFiles {
    place: Place,
    limits: Limits,
}

impl BigFiles {
    pub(crate) fn installed() -> BigFiles {
        BigFiles { place: Box::new(objects::installed), limits: Limits::configured() }
    }

    #[cfg(test)]
    pub(crate) fn at(objects: Objects, limits: Limits) -> BigFiles {
        BigFiles { place: Box::new(move || Some(objects.clone())), limits }
    }

    fn objects(&self) -> Option<Objects> {
        (self.place)().filter(Objects::shared)
    }

    pub(crate) fn limits(&self) -> Limits {
        if self.objects().is_some() { self.limits } else { Limits::INLINE }
    }

    pub(crate) fn kept(&self, folder: &str, revision: &str, body: &[u8]) -> Result<Option<String>, String> {
        if body.len() as u64 <= self.limits.inline {
            return Ok(None);
        }
        let objects = self.objects().ok_or("there is no storage for a file this big")?;
        let key = key(folder, revision)?;
        objects.now().put(&key, body.to_vec(), Put::of("application/octet-stream")).map_err(|error| error.to_string())?;
        Ok(Some(format!("{revision}:{}", hex(&sha256(body)))))
    }

    pub(crate) fn read(&self, folder: &str, revision: &str, mark: &str) -> Result<Option<Vec<u8>>, String> {
        let objects = self.objects().ok_or("the storage that keeps it is not set up")?;
        let most = self.limits.file.max(MEGABYTE);
        let found = objects.now().read(&key(folder, revision)?, most).map_err(|error| error.to_string())?;
        match found {
            Some(body) if mark == format!("{revision}:{}", hex(&sha256(&body))) => Ok(Some(body)),
            Some(_) => Err("it is not what was kept".to_owned()),
            None => Ok(None),
        }
    }

    pub(crate) fn forgotten(&self, folder: &str, revision: &str) {
        let gone = self.objects().zip(key(folder, revision).ok()).map(|(objects, key)| objects.now().delete(&key));
        if let Some(Err(error)) = gone {
            tracing::warn!(%error, "a past version of a file of an agent's memory stays in the storage");
        }
    }

    pub(crate) fn swept(&self, folder: &str, revisions: &[String]) {
        let Some(objects) = self.objects() else { return };
        if let Err(error) = sweep(&objects, folder, revisions, SETTLED) {
            tracing::warn!(%error, "past versions of an agent's memory stay in the storage");
        }
    }
}

pub(crate) fn folder_of(owner: &str, agent: &str) -> String {
    hex(&sha256(format!("{owner}\n{agent}").as_bytes()))
}

fn key(folder: &str, revision: &str) -> Result<Key, String> {
    Key::of(SPACE, &[folder, revision]).map_err(|error| error.to_string())
}

pub(crate) fn sweep(objects: &Objects, folder: &str, revisions: &[String], settled: Duration) -> objects::Result<()> {
    let before = SystemTime::now().checked_sub(settled).and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    let before = before.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0));
    let mut cursor: Option<String> = None;
    loop {
        let page = objects.now().list(&format!("{SPACE}/{folder}/"), cursor.as_deref(), PAGE)?;
        for listed in page.objects {
            let key = Key::new(listed.key)?;
            let unused = !revisions.iter().any(|revision| revision == key.name());
            if unused && listed.modified > 0 && listed.modified < before {
                objects.now().delete(&key)?;
            }
        }
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => return Ok(()),
        }
    }
}
