use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use platform::sync::Locked;

pub const ANSWERING_ELSEWHERE: &str =
    "This conversation is answering in another window. Wait for it to finish, then send again.";

const TRIES: usize = 16;

#[derive(Debug)]
struct Held {
    file: File,
    path: PathBuf,
}

impl Drop for Held {
    fn drop(&mut self) {
        if platform::LOCK_FILES_CAN_BE_REMOVED && platform::is_file_at(&self.file, &self.path) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

type Then = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Waiting {
    lost: bool,
    then: Vec<Then>,
}

#[derive(Clone, Default)]
pub struct Loss(Arc<Mutex<Waiting>>);

impl std::fmt::Debug for Loss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Loss").field(&self.told()).finish()
    }
}

impl Loss {
    pub fn tell(&self) -> bool {
        let then = {
            let mut waiting = self.0.locked();
            if waiting.lost {
                return false;
            }
            waiting.lost = true;
            std::mem::take(&mut waiting.then)
        };
        then.into_iter().for_each(|then| then());
        true
    }

    pub fn told(&self) -> bool {
        self.0.locked().lost
    }

    pub fn then(&self, then: impl FnOnce() + Send + 'static) {
        {
            let mut waiting = self.0.locked();
            if !waiting.lost {
                waiting.then.push(Box::new(then));
                return;
            }
        }
        then();
    }
}

#[derive(Default)]
pub struct Hold {
    guard: Option<Box<dyn Send + Sync>>,
    losses: Vec<Loss>,
}

impl std::fmt::Debug for Hold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Hold").field(&self.held()).finish()
    }
}

impl Hold {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn until_dropped(guard: impl Send + Sync + 'static) -> Self {
        Self { guard: Some(Box::new(guard)), losses: Vec::new() }
    }

    pub fn until_lost(guard: impl Send + Sync + 'static, loss: Loss) -> Self {
        Self { guard: Some(Box::new(guard)), losses: vec![loss] }
    }

    pub fn with(self, more: Hold) -> Self {
        let losses = self.losses.iter().chain(&more.losses).cloned().collect();
        Self { guard: Some(Box::new((self, more))), losses }
    }

    pub fn held(&self) -> bool {
        self.guard.is_some()
    }

    pub fn when_lost(&self, then: &(dyn Fn() -> Then + '_)) {
        self.losses.iter().for_each(|loss| loss.then(then()));
    }
}

pub(super) fn take(path: &Path) -> Result<Hold, String> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    for _ in 0..TRIES {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(|error| error.to_string())?;
        match file.try_lock() {
            Ok(()) if platform::is_file_at(&file, path) => {
                return Ok(Hold::until_dropped(Held { file, path: path.to_owned() }));
            }
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(ANSWERING_ELSEWHERE.to_owned()),
            Err(TryLockError::Error(error)) => return Err(error.to_string()),
        }
    }
    Err(ANSWERING_ELSEWHERE.to_owned())
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
