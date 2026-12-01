use std::collections::BTreeMap;
use std::sync::Arc;

use llm_providers::scripted::{Keeper, Saved, Saving, fits};
use serde::{Deserialize, Serialize};

use super::documents::Documents;
use super::{Shared, revision};
use crate::secrets::{SecretStore, secret_named};

const KIND: &str = "plugin-data";
const TEXT: &str = "text";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    revision: String,
    text: String,
    sealed: bool,
}

pub(crate) struct PluginData {
    documents: Documents,
    secrets: Arc<dyn SecretStore>,
}

fn id(plugin: &str, key: &str) -> String {
    format!("{plugin}/{key}")
}

fn slot(plugin: &str, key: &str, revision: &str) -> domain::SecretId {
    secret_named(KIND, &format!("{plugin}/{key}/{revision}"))
}

impl PluginData {
    pub(crate) fn on(shared: &Shared, secrets: Arc<dyn SecretStore>) -> Self {
        Self { documents: shared.documents(), secrets }
    }

    fn forgotten(&self, plugin: &str, key: &str, former: &Kept) {
        if former.sealed
            && let Err(error) = self.secrets.delete(slot(plugin, key, &former.revision))
        {
            tracing::warn!(%error, plugin, key, "a former secret of a plugin was left in the vault");
        }
    }

    fn replaced(&self, plugin: &str, key: &str, next: &Kept, seen: Option<&str>) -> Result<Kept, String> {
        self.documents.update::<Kept, Kept>(KIND, &id(plugin, key), &mut |kept| {
            fits(Some(&kept.revision), seen, key)?;
            Ok(std::mem::replace(kept, next.clone()))
        })
    }
}

impl Keeper for PluginData {
    fn saved(&self, plugin: &str, key: &str) -> Result<Option<Saved>, String> {
        for _ in 0..4 {
            let found: Option<Kept> = self.documents.fresh(KIND, &id(plugin, key))?;
            let Some(kept) = found.filter(|kept| !kept.revision.is_empty()) else { return Ok(None) };
            if !kept.sealed {
                return Ok(Some(Saved { text: kept.text, secret: false, revision: kept.revision }));
            }
            let opened = self.secrets.get(slot(plugin, key, &kept.revision))?;
            if let Some(text) = opened.and_then(|mut secrets| secrets.remove(TEXT)) {
                return Ok(Some(Saved { text, secret: true, revision: kept.revision }));
            }
        }
        Err(format!("the secret {key} of {plugin} is not in the vault"))
    }

    fn save(&self, plugin: &str, key: &str, saving: &Saving<'_>) -> Result<String, String> {
        let mut next = Kept { revision: revision(), text: saving.text.to_owned(), sealed: saving.secret };
        if saving.secret {
            next.text = String::new();
            let secret = BTreeMap::from([(TEXT.to_owned(), saving.text.to_owned())]);
            self.secrets.set(slot(plugin, key, &next.revision), &secret)?;
        }
        match self.replaced(plugin, key, &next, saving.seen) {
            Ok(former) => {
                self.forgotten(plugin, key, &former);
                Ok(next.revision)
            }
            Err(error) => {
                self.forgotten(plugin, key, &next);
                Err(error)
            }
        }
    }

    fn discard(&self, plugin: &str, key: &str, seen: Option<&str>) -> Result<(), String> {
        let former = self.replaced(plugin, key, &Kept::default(), seen)?;
        self.forgotten(plugin, key, &former);
        Ok(())
    }

    fn keys(&self, plugin: &str) -> Result<Vec<String>, String> {
        let prefix = id(plugin, "");
        let mut keys = Vec::new();
        for found in self.documents.ids(KIND, &prefix)? {
            let Some(key) = found.strip_prefix(&prefix) else { continue };
            if self.documents.fresh::<Kept>(KIND, &found)?.is_some_and(|kept| !kept.revision.is_empty()) {
                keys.push(key.to_owned());
            }
        }
        Ok(keys)
    }
}

#[cfg(test)]
#[path = "plugin_data_tests.rs"]
mod tests;
