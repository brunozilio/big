use crate::api::Reply;
use domain::account_pool;
use domain::provider::{ModelProvider, ProviderAccount, ProviderBook, ProviderKey};
use llm_providers::Config;
use platform::sync::Locked;

use super::{ModelProviders, slot};

const SUBJECT_SHOWN: usize = 8;

pub(crate) type Allows = dyn Fn(ModelProvider, &str) -> bool;

pub(super) fn identity(config: &Config, name: &str) -> Option<String> {
    let tokens = config.auth.as_ref()?;
    let subject = || {
        let subject = tokens.subject.as_deref()?;
        Some(format!("{name} · {}", subject.chars().take(SUBJECT_SHOWN).collect::<String>()))
    };
    tokens.email.clone().or_else(|| (!tokens.account_id.is_empty()).then(|| tokens.account_id.clone())).or_else(subject)
}

pub(super) fn unnamed(config: &Config, label: String, kept: usize) -> String {
    match (&config.auth, kept) {
        (Some(_), 1..) => format!("{label} #{}", kept + 1),
        _ => label,
    }
}

impl ModelProviders {
    pub(super) fn place(&self, provider: ModelProvider, label: &str, config: &Config) -> (String, String) {
        let book = self.store.load();
        let fresh = || uuid::Uuid::new_v4().to_string();
        let found = agent_engine::providers::find(provider);
        let Some(key) = found.and_then(|found| found.account_key(config)) else {
            return (book.slot_for(provider, label, fresh), label.to_owned());
        };
        let key_of = |account: &ProviderAccount| {
            let kept = self.account_key(provider, &account.id).ok()?;
            let kept = Config::parse(found?, kept.secret()).ok()?;
            found?.account_key(&kept)
        };
        let keys: Vec<_> = book.accounts(provider).iter().map(|account| (account, key_of(account))).collect();
        let same = keys.iter().find(|(_, kept)| kept.as_ref() == Some(&key));
        let other = keys.iter().any(|(account, kept)| kept.is_some() && account.label.eq_ignore_ascii_case(label));
        let id = match same {
            Some((account, _)) => account.id.clone(),
            None if other => fresh(),
            None => book.slot_for(provider, label, fresh),
        };
        let label = book.named_apart(provider, label, &id);
        (id, label)
    }

    pub fn remove_account(&self, provider: ModelProvider, wanted: &str) -> Reply {
        let mut gone = Vec::new();
        let result = self.change(&mut |book| {
            gone = vec![book.remove(provider, wanted)?];
            Ok(())
        });
        let result = result.and_then(|()| self.forgotten(provider, &gone));
        self.answer(provider, result)
    }

    pub fn keys(&self, provider: ModelProvider) -> Result<Vec<(String, ProviderKey)>, String> {
        self.keys_under(provider, &super::gate::allows)
    }

    pub(crate) fn way_of(&self, provider: ModelProvider, account: &ProviderAccount) -> String {
        if !account.way.is_empty() {
            return account.way.clone();
        }
        let Some(found) = agent_engine::providers::find(provider) else { return String::new() };
        let Ok(key) = self.account_key(provider, &account.id) else { return String::new() };
        Config::parse(found, key.secret())
            .map(|config| llm_providers::ways::method_of(found, &config))
            .unwrap_or_default()
    }

    fn uses(&self, provider: ModelProvider, account: &ProviderAccount, allows: &Allows) -> bool {
        allows(provider, &self.way_of(provider, account))
    }

    pub fn usable_key(&self, provider: ModelProvider) -> Result<ProviderKey, String> {
        let book = self.store.load();
        let allows: &Allows = &super::gate::allows;
        if book.get(provider).is_none_or(|account| self.uses(provider, account, allows)) {
            return self.key(provider);
        }
        let allowed = book.accounts(provider).iter().find(|account| self.uses(provider, account, allows));
        let name = agent_engine::providers::name(provider);
        let account = allowed.ok_or_else(|| format!("{name} has no account this server uses"))?;
        self.account_key(provider, &account.id)
    }

    pub fn refused(&self, provider: ModelProvider) -> bool {
        self.refused_under(provider, &super::gate::allows)
    }

    pub(crate) fn refused_under(&self, provider: ModelProvider, allows: &Allows) -> bool {
        let book = self.store.load();
        let accounts = book.accounts(provider);
        !accounts.is_empty() && accounts.iter().all(|account| !self.uses(provider, account, allows))
    }

    pub(crate) fn keys_under(
        &self,
        provider: ModelProvider,
        allows: &Allows,
    ) -> Result<Vec<(String, ProviderKey)>, String> {
        let book = self.store.load();
        let active = book.get(provider).is_none_or(|account| self.uses(provider, account, allows));
        if !active && self.refused_under(provider, allows) {
            let name = agent_engine::providers::name(provider);
            return Err(format!("{name} is connected only with a way this server does not use"));
        }
        let first = (agent_engine::providers::name(provider), self.key(provider)?);
        let accounts = book.accounts(provider);
        let run = {
            let mut runs = self.runs.locked();
            let counter = runs.entry(provider).or_default();
            *counter += 1;
            *counter - 1
        };
        let mut order = account_pool::order(book.balance(provider), accounts.len(), book.active_index(provider), run);
        if !active {
            order = account_pool::order(account_pool::Balance::Failover, accounts.len(), book.active_index(provider), run);
        }
        let keys: Vec<(String, ProviderKey)> = order
            .into_iter()
            .filter(|at| self.uses(provider, &accounts[*at], allows))
            .filter_map(|at| {
                let key = self.account_key(provider, &accounts[at].id).ok()?;
                Some((accounts[at].label.clone(), key))
            })
            .collect();
        Ok(if keys.is_empty() && active { vec![first] } else { keys })
    }

    pub fn disconnect(&self, provider: ModelProvider) -> Reply {
        let mut gone = Vec::new();
        let result = self.change(&mut |book| {
            gone = book.disconnect(provider);
            Ok(())
        });
        let result = result.and_then(|()| self.forgotten(provider, &gone));
        self.answer(provider, result)
    }

    fn forgotten(&self, provider: ModelProvider, gone: &[ProviderAccount]) -> Result<(), String> {
        gone.iter().try_for_each(|account| self.secrets.delete(slot(provider, &account.id)))
    }

    fn change(&self, change: &mut dyn FnMut(&mut ProviderBook) -> Result<(), String>) -> Result<(), String> {
        let _guard = self.lock.locked();
        let mut outcome = Ok(());
        self.store
            .update(&mut |book| {
                let mut changed = book.clone();
                outcome = change(&mut changed);
                if outcome.is_ok() {
                    *book = changed;
                }
            })
            .map_err(|error| error.to_string())?;
        outcome
    }
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
