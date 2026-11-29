use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use domain::ModelProvider;

use super::{BoxFuture, CancellationToken, Delta, ModelApi, ModelError, OnDelta, Reply, TurnRequest, Via};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serves {
    pub provider: ModelProvider,
    pub model: String,
    pub rule: Option<String>,
}

pub struct Account {
    pub label: String,
    pub api: Arc<dyn ModelApi>,
    pub serves: Option<Serves>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account").field("label", &self.label).field("serves", &self.serves).finish_non_exhaustive()
    }
}

pub struct Pooled {
    accounts: Vec<Account>,
    current: AtomicUsize,
    main: String,
    home: ModelProvider,
}

impl std::fmt::Debug for Pooled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pooled").field("accounts", &self.accounts.len()).finish_non_exhaustive()
    }
}

impl Pooled {
    pub fn new(accounts: Vec<(String, Arc<dyn ModelApi>)>) -> Self {
        let accounts = accounts.into_iter().map(|(label, api)| Account { label, api, serves: None }).collect();
        Self { accounts, current: AtomicUsize::new(0), main: String::new(), home: ModelProvider::default() }
    }

    pub fn serving(main: &str, home: ModelProvider, accounts: Vec<Account>) -> Self {
        Self { accounts, current: AtomicUsize::new(0), main: main.to_owned(), home }
    }

    fn asked(&self, account: &Account, model: &str) -> Option<String> {
        let Some(serves) = &account.serves else { return Some(model.to_owned()) };
        if model == self.main {
            return Some(serves.model.clone());
        }
        if serves.provider == self.home {
            return Some(model.to_owned());
        }
        let known: Vec<&str> = crate::providers::all().iter().map(|provider| provider.id()).collect();
        let routed = domain::routing::route(model, &known).provider;
        (routed == Some(serves.provider.id())).then(|| model.to_owned())
    }

    fn order(&self, model: &str) -> Vec<(usize, String)> {
        let count = self.accounts.len();
        let start = self.current.load(Ordering::Relaxed);
        (0..count)
            .map(|offset| (start + offset) % count)
            .filter_map(|at| self.asked(&self.accounts[at], model).map(|asked| (at, asked)))
            .collect()
    }

    fn stamped(&self, at: usize, model: &str, reply: Reply) -> Reply {
        let account = &self.accounts[at];
        let via = match &account.serves {
            Some(serves) => Some(Via {
                provider: serves.provider.id().to_owned(),
                model: model.to_owned(),
                rule: serves.rule.clone(),
                way: reply.via.as_ref().map(|via| via.way.clone()).unwrap_or_default(),
            }),
            None => reply.via.clone(),
        };
        Reply { account: Some(account.label.clone()), via, ..reply }
    }
}

impl ModelApi for Pooled {
    fn turn<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(self.handed_round(request, on, cancel))
    }
}

impl Pooled {
    async fn handed_round(
        &self,
        request: &TurnRequest,
        on: OnDelta<'_>,
        cancel: &CancellationToken,
    ) -> Result<Reply, ModelError> {
        let order = self.order(&request.model);
        let mut last = Err(ModelError::Unauthorized(format!("no account of the pool serves {}", request.model)));
        for (step, (at, model)) in order.iter().enumerate() {
            let mut wrote = false;
            let asked = TurnRequest { model: model.clone(), ..request.clone() };
            last = {
                let mut seen = |delta: Delta| {
                    wrote = true;
                    on(delta);
                };
                self.accounts[*at].api.turn(&asked, &mut seen, cancel).await
            };
            let hands_over =
                last.as_ref().err().and_then(ModelError::failure).is_some_and(domain::account_pool::hands_over);
            if !hands_over || wrote {
                if step > 0 {
                    self.current.store(*at, Ordering::Relaxed);
                }
                return last.map(|reply| self.stamped(*at, model, reply));
            }
            if let Err(error) = &last {
                tracing::warn!(%error, account = %self.accounts[*at].label, "the account is busy or signed out");
            }
            if let Some((next, next_model)) = order.get(step + 1) {
                let from = self.accounts[*at].label.clone();
                let to = self.accounts[*next].label.clone();
                let model = (next_model != model).then(|| next_model.clone());
                on(Delta::HandedOver { from, to, model });
            }
        }
        last
    }
}

#[cfg(test)]
#[path = "pooled_tests.rs"]
mod tests;
