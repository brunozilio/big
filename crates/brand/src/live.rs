use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::{Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use crate::pairs::values;

type Slice = &'static [(&'static str, &'static str)];
type Table = HashMap<&'static str, Slice>;
type Listener = Box<dyn Fn() + Send + Sync>;

const AT_ONCE: &[(&str, &[&str])] = &[
    ("agent", &["mcp_defer_over", "parallel_agents", "undeclared_window"]),
    ("attachments", &["limit_mb"]),
    (
        "auth",
        &[
            "allowed_domains",
            "code_attempts",
            "code_minutes",
            "external_password",
            "lock_minutes",
            "login_attempts",
            "mail_from",
            "methods",
            "session_hours",
            "device_days",
            "smtp_url",
            "sso_client_id",
            "sso_client_secret",
            "sso_issuer",
            "sso_label",
            "sso_scopes",
        ],
    ),
    ("directory", &["logo_most_kb", "most_page", "page"]),
    ("log", &["filter", "terminal"]),
    ("messages", &["exchange", "keep_days", "listed", "wakes"]),
    ("server", &["public_url"]),
    ("web", &["user_agent"]),
];

static STARTED: OnceLock<Table> = OnceLock::new();
static CURRENT: RwLock<Option<&'static Table>> = RwLock::new(None);
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    pub applied: Vec<String>,
    pub restart: Vec<String>,
}

fn found(slice: Slice, key: &str) -> Option<&'static str> {
    slice.iter().find(|(name, _)| *name == key).map(|(_, value)| *value)
}

pub fn at_once(section: &str, key: &str) -> bool {
    AT_ONCE.iter().any(|(name, keys)| *name == section && keys.contains(&key))
}

fn current() -> Option<&'static Table> {
    *CURRENT.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn value(section: &str, key: &str) -> Option<&'static str> {
    let table = if at_once(section, key) { current() } else { STARTED.get() };
    found(table?.get(section).copied()?, key)
}

pub(crate) fn section(name: &str) -> Option<Slice> {
    STARTED.get()?.get(name).copied()
}

fn leaked(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

fn merged(texts: &[String]) -> Table {
    let mut given: HashMap<(String, String), String> = HashMap::new();
    for text in texts {
        for (section, pairs) in values(text).1 {
            given.extend(pairs.into_iter().map(|(key, value)| ((section.clone(), key), value)));
        }
    }
    let overlay = |section: &str, (key, built): (&'static str, &'static str)| {
        let wanted = given.get(&(section.to_owned(), key.to_owned()));
        (key, wanted.filter(|wanted| *wanted != built).map_or(built, |wanted| leaked(wanted)))
    };
    let sections = crate::SECTIONS.iter().map(|(section, pairs)| {
        let pairs: Vec<_> = pairs.iter().map(|pair| overlay(section, *pair)).collect();
        (*section, &*Box::leak(pairs.into_boxed_slice()))
    });
    sections.collect()
}

fn different(from: &Table, to: &Table) -> Vec<(&'static str, &'static str)> {
    let mut keys = Vec::new();
    for (section, pairs) in crate::SECTIONS {
        let (before, after) = (from.get(section).copied().unwrap_or(&[]), to.get(section).copied().unwrap_or(&[]));
        keys.extend(pairs.iter().filter(|(key, _)| found(before, key) != found(after, key)).map(|(key, _)| (*section, *key)));
    }
    keys
}

pub fn on_change(listener: impl Fn() + Send + Sync + 'static) {
    LISTENERS.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(listener));
}

pub fn load(texts: &[String]) -> Changed {
    let fresh = merged(texts);
    let started = STARTED.get_or_init(|| fresh.clone());
    let before = current().unwrap_or(started);
    let applied: Vec<String> = different(before, &fresh)
        .into_iter()
        .filter(|(section, key)| at_once(section, key))
        .map(|(section, key)| format!("{section}.{key}"))
        .collect();
    let restart = different(started, &fresh)
        .into_iter()
        .filter(|(section, key)| !at_once(section, key))
        .map(|(section, key)| format!("{section}.{key}"))
        .collect();
    if current().is_none() || !different(before, &fresh).is_empty() {
        *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Box::leak(Box::new(fresh)));
    }
    if !applied.is_empty() {
        for listener in LISTENERS.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            listener();
        }
    }
    Changed { applied, restart }
}

#[derive(Clone, Copy)]
pub struct Setting {
    section: &'static str,
    key: &'static str,
    built: &'static str,
}

impl Setting {
    pub const fn new(section: &'static str, key: &'static str, built: &'static str) -> Self {
        Self { section, key, built }
    }

    pub fn get(&self) -> &'static str {
        value(self.section, self.key).unwrap_or(self.built)
    }

    pub fn number(&self, within: RangeInclusive<u64>, otherwise: u64) -> u64 {
        self.get().trim().parse().ok().filter(|number| within.contains(number)).unwrap_or(otherwise)
    }

    pub fn count(&self, within: RangeInclusive<u64>, otherwise: u64) -> usize {
        usize::try_from(self.number(within, otherwise)).unwrap_or(usize::MAX)
    }

    pub fn seconds(&self, within: RangeInclusive<u64>, otherwise: u64) -> Duration {
        Duration::from_secs(self.number(within, otherwise))
    }
}

impl std::ops::Deref for Setting {
    type Target = str;

    fn deref(&self) -> &str {
        self.get()
    }
}

impl std::fmt::Display for Setting {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.get())
    }
}

impl std::fmt::Debug for Setting {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}", self.section, self.key)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn every_key_that_applies_at_once_is_a_declared_one() {
        for (section, keys) in AT_ONCE {
            for key in *keys {
                let declared = crate::SECTIONS.iter().any(|(name, pairs)| name == section && found(pairs, key).is_some());
                assert!(declared, "{section}.{key}");
            }
        }
    }

    #[test]
    fn a_number_that_is_not_one_or_is_out_of_its_bounds_is_the_usual_one() {
        let of = |text: &'static str| Setting::new("nowhere", "none", text);
        assert_eq!(of(" 12 ").number(1..=20, 5), 12);
        for bad in ["", "x", "-3", "0", "21", "1.5", "99999999999999999999999"] {
            assert_eq!(of(bad).number(1..=20, 5), 5, "{bad:?}");
        }
        assert_eq!((of("20").count(1..=20, 5), of("1").seconds(1..=20, 5)), (20, Duration::from_secs(1)));
    }

    #[test]
    fn a_live_key_changes_at_once_and_the_others_wait_for_the_next_start() {
        let heard = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&heard);
        on_change(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(load(&["[server]\nport = \"7001\"\n".to_owned()]).applied, Vec::<String>::new());
        assert_eq!(crate::server::PORT.trim(), "7001", "the file rules the start");
        let text = "[server]\nport = \"7002\"\n[log]\nfilter = \"debug\"\n[auth]\nmode = \"shared\"\n[nope]\nx = \"1\"\n";
        let changed = load(&[text.to_owned()]);
        assert_eq!(changed.applied, ["log.filter"]);
        assert_eq!((changed.restart.len(), changed.restart.contains(&"server.port".to_owned())), (2, true));
        assert_eq!((crate::log::FILTER.get(), crate::server::PORT.get()), ("debug", "7001"));
        assert_ne!(crate::auth::MODE.get(), "shared", "the sign-in mode never changes under a running server");
        assert_eq!(heard.load(Ordering::SeqCst), 1);
        assert_eq!(load(&[text.to_owned()]).applied, Vec::<String>::new());
        assert_eq!(load(&["[server]\nport = \"7001\"\n".to_owned()]).applied, ["log.filter"]);
        assert_eq!(crate::log::FILTER.get(), crate::log::FILTER.built);
    }
}
