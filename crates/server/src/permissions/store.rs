use std::sync::{PoisonError, RwLock};

use ::store::{Preferences, Store};
use domain::permission::allowed::Change;
use domain::permission::{Allowed, Behavior, Grant, Rule, Source, Via};
use serde::Serialize;
use serde_json::{Value, json};

pub(super) const KEY: &str = "permissions.allowed";
const GOOD: &str = "permissions.allowed.good";
const SEEDED: &str = "permissions.defaults";
const VERSION: u64 = 1;
const SESSION_LASTS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    LastGood,
    Closed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Problem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<Rule>,
}

impl Problem {
    fn closes(&self) -> bool {
        self.fallback == Some(Fallback::Closed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub allowed: Allowed,
    pub problem: Option<Problem>,
}

struct Decoded {
    allowed: Allowed,
    dropped: Vec<Rule>,
}

enum Read {
    Missing,
    Found(Decoded),
    Broken(String),
}

static PROBLEM: RwLock<Option<Problem>> = RwLock::new(None);

pub fn problem() -> Option<Problem> {
    PROBLEM.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub(super) fn set_problem(problem: Option<Problem>) {
    *PROBLEM.write().unwrap_or_else(PoisonError::into_inner) = problem;
}

fn decoded(value: Value) -> Result<Decoded, String> {
    let grants = match value {
        Value::Array(_) => value,
        Value::Object(mut fields) => match fields.get("schema_version").and_then(Value::as_u64) {
            Some(VERSION) => fields.remove("grants").unwrap_or(Value::Null),
            other => return Err(format!("schema_version {other:?} is not {VERSION}")),
        },
        other => return Err(format!("expected the saved grants, found {other}")),
    };
    let rules = serde_json::from_value::<Vec<Rule>>(grants).map_err(|error| error.to_string())?;
    let dropped: Vec<Rule> = rules.iter().filter(|rule| rule.loose()).cloned().collect();
    if !dropped.is_empty() {
        tracing::warn!(?dropped, "a saved grant for everything is left out");
    }
    Ok(Decoded { allowed: Allowed::of(rules), dropped })
}

fn encoded(allowed: &Allowed) -> Value {
    json!({ "schema_version": VERSION, "grants": allowed })
}

trait Origin {
    fn found(&mut self, key: &str) -> store::Result<Option<Value>>;
}

struct Seen<'a> {
    store: &'a Store,
    text: Option<&'a str>,
}

impl Origin for Seen<'_> {
    fn found(&mut self, key: &str) -> store::Result<Option<Value>> {
        if key != KEY {
            return self.store.preference(key);
        }
        Ok(self.text.map(serde_json::from_str).transpose()?)
    }
}

struct Reading<'a>(&'a Store);

impl Origin for Reading<'_> {
    fn found(&mut self, key: &str) -> store::Result<Option<Value>> {
        self.0.preference(key)
    }
}

impl Origin for Preferences<'_> {
    fn found(&mut self, key: &str) -> store::Result<Option<Value>> {
        self.get(key)
    }
}

fn read(source: &mut dyn Origin, key: &str) -> Read {
    match source.found(key) {
        Ok(None) => Read::Missing,
        Ok(Some(value)) => decoded(value).map_or_else(Read::Broken, Read::Found),
        Err(error) => Read::Broken(error.to_string()),
    }
}

pub(super) fn closed() -> Allowed {
    Allowed::of([
        Rule::new(Grant::Command("*".into()), Behavior::Deny),
        Rule::new(Grant::Site("*".into()), Behavior::Deny),
    ])
}

fn told(problem: Problem) -> Option<Problem> {
    (problem != Problem::default()).then_some(problem)
}

pub fn loaded(store: &Store) -> Kept {
    loaded_from(&mut Reading(store))
}

pub(super) fn marked(store: &Store) -> store::Result<(Option<String>, Kept)> {
    let found = store.preference_marked(KEY)?;
    let text = found.as_ref().map(|(_, text)| text.as_str());
    let kept = loaded_from(&mut Seen { store, text });
    Ok((found.map(|(mark, _)| mark), kept))
}

fn loaded_from(source: &mut dyn Origin) -> Kept {
    let error = match read(source, KEY) {
        Read::Missing => return Kept { allowed: Allowed::default(), problem: None },
        Read::Found(Decoded { allowed, dropped }) => {
            return Kept { allowed, problem: told(Problem { dropped, ..Problem::default() }) };
        }
        Read::Broken(error) => error,
    };
    tracing::error!(%error, "the saved permission list does not load");
    let error = Some(error);
    match read(source, GOOD) {
        Read::Found(Decoded { allowed, dropped }) => {
            Kept { allowed, problem: told(Problem { fallback: Some(Fallback::LastGood), error, dropped }) }
        }
        _ => Kept { allowed: closed(), problem: told(Problem { fallback: Some(Fallback::Closed), error, dropped: Vec::new() }) },
    }
}

pub fn kept(store: &Store) -> Allowed {
    loaded(store).allowed
}

fn keepable(allowed: &Allowed, shared: bool, now: u64) -> Allowed {
    if shared { allowed.lasting(now, SESSION_LASTS) } else { allowed.kept(now) }
}

fn written(kept: &mut Preferences<'_>, allowed: &Allowed) -> store::Result<()> {
    let value = encoded(allowed);
    for key in [KEY, GOOD] {
        if kept.get(key).ok().flatten().as_ref() != Some(&value) {
            kept.set(key, &value)?;
        }
    }
    Ok(())
}

pub(super) struct Settled {
    pub allowed: Allowed,
    pub kept: Option<(Option<String>, Allowed)>,
}

pub(super) fn changed(
    store: &Store,
    now: u64,
    mended: bool,
    fleeting: Vec<Rule>,
    apply: Change<'_>,
) -> store::Result<Settled> {
    let shared = store.database().shared();
    store.with_preferences(|kept| {
        let Kept { allowed, problem } = loaded_from(kept);
        if !mended && problem.as_ref().is_some_and(Problem::closes) {
            return Ok(Settled { allowed, kept: None });
        }
        let mut allowed = Allowed::of(fleeting.into_iter().chain(allowed.rules().iter().cloned()));
        if !apply(&mut allowed) {
            return Ok(Settled { allowed, kept: None });
        }
        let lasting = keepable(&allowed, shared, now);
        written(kept, &lasting)?;
        let fleeting = if shared { Vec::new() } else { allowed.fleeting() };
        let allowed = Allowed::of(fleeting.into_iter().chain(lasting.rules().iter().cloned()));
        Ok(Settled { allowed, kept: Some((kept.mark(KEY)?, lasting)) })
    })
}

#[cfg(test)]
pub(super) fn saved(store: &Store, allowed: &Allowed, now: u64) -> store::Result<()> {
    changed(store, now, true, Vec::new(), &mut |kept| {
        kept.clone_from(allowed);
        true
    })
    .map(drop)
}

pub(super) fn seeded(store: &Store, now: u64) -> Kept {
    let shared = store.database().shared();
    let made = store.with_preferences(|kept| {
        let mut found = loaded_from(kept);
        if found.problem.is_some() {
            return Ok(found);
        }
        if kept.get(SEEDED)?.is_none() {
            let source = Source::new(Via::Defaults, now);
            for grant in orchestrator::starting_commands().grants() {
                found.allowed.add(Rule { source: Some(source.clone()), ..Rule::from(grant) });
            }
            kept.set(SEEDED, &json!(true))?;
        }
        written(kept, &keepable(&found.allowed, shared, now))?;
        Ok(found)
    });
    made.unwrap_or_else(|error| {
        tracing::warn!(%error, "the default allowed list could not be saved");
        loaded(store)
    })
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
