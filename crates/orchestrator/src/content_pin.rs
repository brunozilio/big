use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use content::generation::{self, Generation, Pin, Pins, reached};
use domain::workflow::{ItemId, WorkItem};

use crate::activation::Script;
use crate::error::{Error, Result};
use crate::shared::Shared;

const MOST: usize = 256;

#[derive(Debug, Clone)]
struct Started {
    stamp: String,
    generation: Generation,
    script: Arc<Script>,
}

#[derive(Debug, Default)]
pub struct StartedCode(Mutex<HashMap<ItemId, Started>>);

impl StartedCode {
    fn held(&self) -> MutexGuard<'_, HashMap<ItemId, Started>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn clear(&self) {
        self.held().clear();
    }

    fn keep(&self, item: &ItemId, started: Started) {
        let mut held = self.held();
        if held.len() >= MOST {
            held.clear();
        }
        held.insert(item.clone(), started);
    }
}

fn shared_pins(item: &WorkItem) -> Option<Arc<dyn Pins>> {
    generation::pins().filter(|_| !item.is_ended())
}

impl Shared {
    pub(crate) fn script_started(&self, item: &WorkItem) -> Result<Arc<Script>> {
        let started = match shared_pins(item) {
            Some(pins) => self.started(item, pins.as_ref())?,
            None => None,
        };
        started.map_or_else(|| self.script_within(&item.input, &item.workflow), |started| Ok(started.script))
    }

    pub fn script_run(&self, item: &WorkItem) -> Result<Arc<Script>> {
        let Some(pins) = shared_pins(item) else { return self.script_for(item) };
        let started = match self.started(item, pins.as_ref())? {
            Some(started) => started,
            None => {
                pins.pin(&item.id.to_string(), &self.pin_now(item)?).map_err(Error::Content)?;
                let replaced = || Error::Content("the code the item started with was just replaced".to_owned());
                self.started(item, pins.as_ref())?.ok_or_else(replaced)?
            }
        };
        reached(&started.generation, Duration::ZERO).map_err(|behind| Error::Content(behind.to_string()))?;
        Ok(started.script)
    }

    pub(crate) fn begin_code(&self, item: &WorkItem) {
        let Some(pins) = shared_pins(item) else { return };
        let begun = self.pin_now(item).map_err(|error| error.to_string());
        if let Err(error) = begun.and_then(|pin| pins.pin(&item.id.to_string(), &pin)) {
            tracing::debug!(%error, item = %item.id, "the code of an item is kept when it first runs");
        }
    }

    pub fn take_new_code(&self, item: &WorkItem) {
        let Some(pins) = shared_pins(item) else {
            self.unpin(&item.id);
            return;
        };
        let id = item.id.to_string();
        let replaced = self.pin_now(item).map_err(|error| error.to_string()).and_then(|pin| pins.replace(&id, &pin));
        if let Err(error) = replaced {
            tracing::warn!(%error, item = %id, "the new code of an item could not be kept; the one that runs it takes its own");
            self.unpin(&item.id);
        }
    }

    pub fn unpin(&self, id: &ItemId) {
        forget(self, id);
        self.pinned.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
    }

    fn pin_now(&self, item: &WorkItem) -> Result<Pin> {
        let generation = generation::current().unwrap_or_default();
        let script = self.script_within(&item.input, &item.workflow)?;
        Ok(Pin { generation, modules: script.modules().to_vec() })
    }

    fn started(&self, item: &WorkItem, pins: &dyn Pins) -> Result<Option<Started>> {
        let id = item.id.to_string();
        let Some(stamp) = pins.stamp(&id).map_err(Error::Content)? else {
            self.started_code.held().remove(&item.id);
            return Ok(None);
        };
        let known = self.started_code.held().get(&item.id).filter(|known| known.stamp == stamp).cloned();
        if known.is_some() {
            return Ok(known);
        }
        let Some(Pin { generation, modules }) = pins.pinned(&id).map_err(Error::Content)? else { return Ok(None) };
        let same = self.script_within(&item.input, &item.workflow).ok().filter(|script| script.modules() == modules);
        let script = match same {
            Some(script) => script,
            None => Arc::new(Script::of(modules, &item.workflow).map_err(Error::Script)?),
        };
        let started = Started { stamp, generation, script };
        self.started_code.keep(&item.id, started.clone());
        Ok(Some(started))
    }
}

pub(crate) fn forget(shared: &Shared, id: &ItemId) {
    shared.started_code.held().remove(id);
    if let Some(pins) = generation::pins()
        && let Err(error) = pins.forget(&id.to_string())
    {
        tracing::warn!(%error, item = %id, "the code an item started with is still kept");
    }
}
