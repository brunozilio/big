use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use domain::ModelOption;
use domain::provider::{ModelProvider, ProviderAccount};
use platform::sync::Locked;

use super::ModelProviders;

const KEEP_SECONDS: i64 = 300;
const KEEP_KEY: &str = "routing_catalog_seconds";

#[derive(Debug, Clone)]
pub(crate) struct Held {
    provider: ModelProvider,
    read_at: i64,
    models: Vec<ModelOption>,
    picks: HashMap<String, Option<String>>,
}

pub(crate) type Listed = Arc<Mutex<HashMap<String, Held>>>;

fn keep_seconds() -> i64 {
    brand::section(llm_providers::scripted::SECTION)
        .iter()
        .find(|(key, _)| *key == KEEP_KEY)
        .and_then(|(_, value)| value.trim().parse::<i64>().ok())
        .unwrap_or(KEEP_SECONDS)
}

impl ModelProviders {
    fn held(&self, handle: &str) -> Option<Held> {
        let keep = keep_seconds();
        let now = self.now();
        let mut listed = self.listed.locked();
        let fresh = listed.get(handle).is_some_and(|held| keep <= 0 || now.saturating_sub(held.read_at) < keep);
        if !fresh {
            listed.remove(handle);
        }
        listed.get(handle).cloned()
    }

    pub(crate) fn account_models(
        &self,
        provider: ModelProvider,
        account: &ProviderAccount,
    ) -> Option<Vec<ModelOption>> {
        if let Some(held) = self.held(&account.handle) {
            return Some(held.models);
        }
        let key = self.account_key(provider, &account.id).ok()?;
        let models: Vec<ModelOption> = match self.catalog.models(provider, key) {
            Ok(models) => models.into_iter().filter(|model| !model.id.trim().is_empty()).collect(),
            Err(error) => {
                tracing::warn!(%error, "the account's catalog could not be read for routing");
                return None;
            }
        };
        let held = Held { provider, read_at: self.now(), models: models.clone(), picks: HashMap::new() };
        self.listed.locked().insert(account.handle.clone(), held);
        Some(models)
    }

    pub(crate) fn catalog_tier(
        &self,
        provider: ModelProvider,
        way: &str,
        account: &ProviderAccount,
        tier: &str,
    ) -> Option<String> {
        let models = self.account_models(provider, account)?;
        let kept = self.listed.locked().get(&account.handle).and_then(|held| held.picks.get(tier).cloned());
        if let Some(kept) = kept {
            return kept;
        }
        let tiers = agent_engine::tiers::current();
        let asked = (tier, tiers.weight(tier));
        let picked = llm_providers::ways::catalog_pick(agent_engine::providers::find(provider)?, way, asked, &models);
        if let Some(held) = self.listed.locked().get_mut(&account.handle) {
            held.picks.insert(tier.to_owned(), picked.clone());
        }
        picked
    }

    pub(crate) fn lists(
        &self,
        model: &str,
        provider: ModelProvider,
        home: ModelProvider,
        account: Option<&ProviderAccount>,
    ) -> bool {
        let Some(account) = account else { return true };
        let bare = model.split_once(':').is_none_or(|(prefix, _)| prefix != provider.id());
        let asks = bare
            && provider != home
            && agent_engine::providers::find(provider).is_some_and(|found| found.serves_listed());
        if !asks {
            return true;
        }
        match self.account_models(provider, account) {
            Some(models) if !models.is_empty() => models.iter().any(|known| known.is_named(model)),
            _ => true,
        }
    }

    pub(crate) fn forget_catalogs(&self, provider: ModelProvider) {
        self.listed.locked().retain(|_, held| held.provider != provider);
    }
}
