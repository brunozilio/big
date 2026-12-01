use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use database::{Conn, Heard, Listener, tell};
use platform::sync::Locked;

use crate::db::Db;

const CHANNEL: &str = "kept_state";
const KEPT_FOR: Duration = Duration::from_secs(30);
const KEPT_AT_MOST: usize = 2_048;

pub(crate) type Follower = Arc<dyn Fn(Option<&str>) + Send + Sync>;

#[derive(Default)]
struct Held {
    values: Mutex<HashMap<String, (Instant, Arc<str>)>>,
    generation: AtomicU64,
    followers: Mutex<Vec<Follower>>,
}

impl Held {
    fn forget(&self, key: Option<&str>) {
        {
            let mut values = self.values.locked();
            self.generation.fetch_add(1, Ordering::SeqCst);
            match key {
                Some(key) => {
                    values.remove(key);
                }
                None => values.clear(),
            }
        }
        let followers = self.followers.locked().clone();
        followers.iter().for_each(|follower| follower(key));
    }
}

pub(crate) struct Cache {
    held: Arc<Held>,
    listener: Option<Listener>,
}

impl Cache {
    pub(crate) fn on(db: &Db) -> Self {
        let held = Arc::new(Held::default());
        let hearing = Arc::clone(&held);
        let heard = move |heard: Heard| match heard {
            Heard::Told(key) => hearing.forget(Some(&key)),
            Heard::Again => hearing.forget(None),
        };
        let listener = db.database().listen(CHANNEL, Arc::new(heard)).unwrap_or_else(|error| {
            tracing::warn!(%error, "changes made by other servers are only seen by reading again");
            None
        });
        Self { held, listener }
    }

    pub(crate) fn follow(&self, follower: Follower) {
        self.held.followers.locked().push(follower);
    }

    pub(crate) fn told(conn: &mut dyn Conn, key: &str) -> database::Result<()> {
        tell(conn, CHANNEL, key)
    }

    pub(crate) fn forget(&self, key: &str) {
        let mut values = self.held.values.locked();
        self.held.generation.fetch_add(1, Ordering::SeqCst);
        values.remove(key);
    }

    pub(crate) fn forget_all(&self) {
        let mut values = self.held.values.locked();
        self.held.generation.fetch_add(1, Ordering::SeqCst);
        values.clear();
    }

    pub(crate) fn read<E>(&self, key: &str, read: impl FnOnce() -> Result<String, E>) -> Result<Arc<str>, E> {
        if self.listener.is_none() {
            return read().map(Arc::from);
        }
        let (kept, generation) = {
            let values = self.held.values.locked();
            let kept = values.get(key).filter(|(at, _)| at.elapsed() < KEPT_FOR).map(|(_, text)| Arc::clone(text));
            (kept, self.held.generation.load(Ordering::SeqCst))
        };
        if let Some(kept) = kept {
            return Ok(kept);
        }
        let text: Arc<str> = Arc::from(read()?);
        let mut values = self.held.values.locked();
        if self.held.generation.load(Ordering::SeqCst) == generation {
            if values.len() >= KEPT_AT_MOST {
                values.clear();
            }
            values.insert(key.to_owned(), (Instant::now(), Arc::clone(&text)));
        }
        Ok(text)
    }
}
