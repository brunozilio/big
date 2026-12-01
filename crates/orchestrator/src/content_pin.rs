use std::sync::{Arc, PoisonError};
use std::time::Duration;

use content::generation::{self, Pins};
use domain::workflow::{ItemId, WorkItem};

use crate::activation::Script;
use crate::error::{Error, Result};
use crate::shared::Shared;

const WAIT: Duration = Duration::from_secs(10);

impl Shared {
    pub(crate) fn script_started(&self, item: &WorkItem) -> Result<Arc<Script>> {
        match generation::pins().filter(|_| !item.is_ended()) {
            Some(pins) => self.script_kept(item, pins.as_ref()),
            None => self.script_within(&item.input, &item.workflow),
        }
    }

    fn script_kept(&self, item: &WorkItem, pins: &dyn Pins) -> Result<Arc<Script>> {
        let id = item.id.to_string();
        let fresh = || {
            let script = self.script_within(&item.input, &item.workflow).map_err(|error| error.to_string())?;
            Ok(script.modules().to_vec())
        };
        let modules = generation::started_with(pins, &id, WAIT, fresh).map_err(Error::Script)?;
        let same = self.script_within(&item.input, &item.workflow).ok().filter(|script| script.modules() == modules);
        let script = match same {
            Some(script) => script,
            None => Arc::new(Script::of(modules, &item.workflow).map_err(Error::Script)?),
        };
        let mut pinned = self.pinned.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(pinned.entry(item.id.clone()).or_insert(script)))
    }
}

pub(crate) fn forget(id: &ItemId) {
    if let Some(pins) = generation::pins()
        && let Err(error) = pins.forget(&id.to_string())
    {
        tracing::warn!(%error, item = %id, "the code an item started with is still kept");
    }
}
