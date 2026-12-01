use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde_json::Value;
use tokio::sync::mpsc;

use crate::backend::Backend;
use crate::chats::Chats;
use crate::live::Live;
use crate::flows::Flows;
use crate::stamps::Stamps;

#[derive(Debug)]
pub struct Followed {
    pub seen: HashMap<String, Value>,
    pub status: String,
    pub suggestion: Option<String>,
    pub work: Value,
    pub wanted: Instant,
    pub screens: Value,
    pub digest: String,
    pub looked: Option<Instant>,
}

impl Default for Followed {
    fn default() -> Self {
        Followed {
            seen: HashMap::new(),
            status: String::new(),
            suggestion: None,
            work: Value::Null,
            wanted: Instant::now(),
            screens: Value::Null,
            digest: String::new(),
            looked: None,
        }
    }
}

#[derive(Debug)]
pub struct Shared {
    pub backend: Backend,
    pub live: Live,
    pub stamps: Stamps,
    pub chats: Chats,
    pub watched: crate::watched::Watched,
    pub flows: Flows,
    pub followed: Mutex<HashMap<String, Followed>>,
    pub answered: Mutex<HashMap<String, Vec<Value>>>,
    pub nudge: mpsc::UnboundedSender<String>,
    pub port: u16,
    pub relayed: Mutex<std::collections::HashSet<u16>>,
    pub callbacks: Mutex<std::collections::HashSet<u16>>,
    pub bundle: &'static [page::Asset],
    pub discovery: Mutex<crate::discover::Discovery>,
    pub usage: Mutex<crate::usage_cache::UsageCache>,
    pub lines: crate::terminal::Lines,
    pub drain: crate::drain::Drain,
    pub ready: crate::ready::Seen,
    pub news: crate::news::News,
    pub runs: crate::cli::Runs,
}

pub type Ctx = Arc<Shared>;

pub fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn language(&self) -> domain::Language {
        self.backend.store.language().unwrap_or_default()
    }

    pub fn follow(&self, session: &str) {
        self.follow_here(session);
        crate::news::session(self, session);
    }

    pub fn follow_here(&self, session: &str) {
        let mut followed = held(&self.followed);
        followed.entry(session.to_owned()).or_default().wanted = Instant::now();
        drop(followed);
        let _ = self.nudge.send(session.to_owned());
    }
}
