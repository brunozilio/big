use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use domain::EngineEvent;
use domain::billing::{Cost, micros};
use domain::budget::Budget;
use domain::ceilings::Ceilings;
use domain::origin::{Attribution, Origin};
use domain::quota::Scope;
use domain::workflow::ItemId;
use jiff::{ToSpan, Zoned};
use store::fence::Claim;
use store::{Ceiling, Hold, Spent, Store};

use crate::protocol::Command;
use crate::shared::now_ms;

const HELD_WAIT: Duration = Duration::from_millis(500);

pub fn attribution(item: &ItemId, step: &str, command: &Command) -> Attribution {
    let origin = command.args["origin"].as_str().and_then(Origin::named).unwrap_or_default();
    Attribution::of_step(item.to_string(), step, origin)
}

fn origin_of(event: &EngineEvent) -> Origin {
    match event {
        EngineEvent::Usage(usage) => usage.attribution.origin,
        EngineEvent::AgentEvent { event, .. } => origin_of(event),
        _ => Origin::Step,
    }
}

impl crate::agent::AgentEffect<'_> {
    pub(crate) fn charge_to(&self, name: &str, state: &domain::workflow::WorkItem, budget_usd: Option<f64>) {
        let application = crate::application::id_of(&state.input);
        let owner = crate::owners::of(&self.shared.store, state);
        let charge = Charge::new(self.item, &self.key.step, name, application, &owner);
        let progress = state.effects.get(&self.key.to_string()).map(|entry| &entry.progress);
        let granted = progress.map(crate::overrun::granted_of).unwrap_or_default();
        let _ = self.charge.set(charge.with_agent_ceiling(budget_usd).with_granted(granted));
    }

    pub(crate) async fn reserved(&self, request: &domain::PromptRequest) -> Reserved {
        let mut request = self.budgeted(request);
        let claim = store::fence::current();
        let (Some(charge), Some(claim)) = (self.charge.get(), claim) else { return Reserved { request, hold: None } };
        if !request.policy.budgets.iter().any(|budget| charge.id_of(budget.scope).is_some()) {
            return Reserved { request, hold: None };
        }
        loop {
            let asked = self.ask_hold(charge, &claim, &request.policy.budgets).await;
            match asked {
                Ok(holds) if holds.iter().any(|hold| hold.granted_micros == 0 && hold.others_micros > 0) => {
                    tokio::time::sleep(HELD_WAIT).await;
                    request = self.budgeted(&request);
                }
                Ok(holds) => {
                    bound(&mut request.policy.budgets, &holds);
                    let store = Arc::clone(&self.shared.store);
                    charge.hold_as(Some(self.key.to_string()));
                    return Reserved { request, hold: Some(HeldSpend { store, id: self.key.to_string() }) };
                }
                Err(error) => {
                    tracing::warn!(%error, item = %self.item, "the spend of a turn could not be reserved yet");
                    tokio::time::sleep(HELD_WAIT).await;
                }
            }
        }
    }

    async fn ask_hold(&self, charge: &Charge, claim: &Arc<Claim>, budgets: &[Budget]) -> store::Result<Vec<Hold>> {
        let since = Month::of(&Zoned::now()).map_or(0, |month| month.since_ms);
        let ceilings: Vec<(Scope, String, u64)> = budgets
            .iter()
            .filter_map(|budget| Some((budget.scope, charge.id_of(budget.scope)?.to_owned(), micros(budget.limit_usd))))
            .collect();
        let who = charge.spent_as(now_ms(), Origin::Step, Cost::default());
        let (store, claim, id) = (Arc::clone(&self.shared.store), Arc::clone(claim), self.key.to_string());
        let shares = self.shared.config.limits.max_parallel_items;
        let asking = move || {
            let asked: Vec<Ceiling<'_>> = ceilings
                .iter()
                .map(|(scope, id, limit)| Ceiling { scope: *scope, id, limit_micros: *limit, since })
                .collect();
            store.hold_spend(&id, &who, &asked, (shares, &claim))
        };
        let stopped = |error: tokio::task::JoinError| store::Error::OutOfRange(error.to_string());
        tokio::task::spawn_blocking(asking).await.map_err(stopped)?
    }

    pub(crate) fn still_free(&self, request: &domain::PromptRequest, scope: Scope) -> bool {
        let Some(charge) = self.charge.get().filter(|charge| charge.id_of(scope).is_some()) else { return false };
        if store::fence::current().is_none() || !charge.grew() {
            return false;
        }
        let unpriced = domain::budget::Unpriced::configured();
        let budgets = self.budgeted(request).policy.budgets;
        budgets.iter().filter(|budget| budget.scope == scope).all(|budget| budget.check(Cost::default(), unpriced).is_ok())
    }

    pub(crate) fn budgeted(&self, request: &domain::PromptRequest) -> domain::PromptRequest {
        let mut request = request.clone();
        let Some(charge) = self.charge.get() else { return request };
        let month = Month::of(&Zoned::now());
        request.policy.budgets = budgets(&self.shared.store, &Ceilings::configured(), charge, self.command, month);
        request
    }
}

fn bound(budgets: &mut [Budget], holds: &[Hold]) {
    for budget in budgets {
        let Some(hold) = holds.iter().find(|hold| hold.scope == budget.scope) else { continue };
        budget.spent.known_micros = hold.spent_micros;
        if hold.granted_micros > 0 {
            let reached = hold.spent_micros.saturating_add(hold.granted_micros);
            budget.limit_usd = budget.limit_usd.min(reached as f64 / 1_000_000.0);
        }
    }
}

#[derive(Debug)]
pub(crate) struct HeldSpend {
    store: Arc<Store>,
    id: String,
}

impl Drop for HeldSpend {
    fn drop(&mut self) {
        if let Err(error) = self.store.release_spend(&self.id) {
            tracing::warn!(%error, "a spend reservation could not be released; it ends with its item's claim");
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reserved {
    pub request: domain::PromptRequest,
    pub hold: Option<HeldSpend>,
}

#[derive(Debug, Default)]
pub struct Charge {
    pub item: String,
    pub step: String,
    pub agent: String,
    pub application: String,
    pub owner: String,
    pub agent_usd: Option<f64>,
    run: Mutex<Cost>,
    extended: Mutex<Vec<(Scope, f64)>>,
    hold: Mutex<Option<String>>,
    seen: Mutex<u64>,
}

impl Charge {
    pub fn new(item: &ItemId, step: &str, agent: &str, application: Option<String>, owner: &str) -> Self {
        Self {
            item: item.to_string(),
            step: step.to_owned(),
            agent: agent.to_owned(),
            application: application.unwrap_or_default(),
            owner: owner.to_owned(),
            ..Self::default()
        }
    }

    pub fn with_agent_ceiling(self, agent_usd: Option<f64>) -> Self {
        Self { agent_usd, ..self }
    }

    fn id_of(&self, scope: Scope) -> Option<&str> {
        let id = match scope {
            Scope::Agent => &self.agent,
            Scope::Application => &self.application,
            Scope::Person => &self.owner,
            _ => return None,
        };
        Some(id.as_str()).filter(|id| !id.is_empty())
    }

    fn hold_as(&self, id: Option<String>) {
        *self.hold.lock().unwrap_or_else(PoisonError::into_inner) = id;
    }

    fn grew(&self) -> bool {
        let spent = self.run_spent().known_micros;
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let grew = spent > *seen;
        *seen = spent;
        grew
    }

    fn spent_as(&self, at: i64, origin: Origin, cost: Cost) -> Spent {
        Spent {
            at,
            item: self.item.clone(),
            step: self.step.clone(),
            agent: self.agent.clone(),
            application: self.application.clone(),
            owner: self.owner.clone(),
            origin,
            cost,
        }
    }

    pub fn run_spent(&self) -> Cost {
        *self.run.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn extend(&self, scope: Scope, reached_usd: f64) {
        let once = (reached_usd - self.extra(scope)).max(0.0);
        self.extended.lock().unwrap_or_else(PoisonError::into_inner).push((scope, once));
    }

    pub fn with_granted(self, granted: Vec<(Scope, f64)>) -> Self {
        Self { extended: Mutex::new(granted), ..self }
    }

    pub fn granted(&self) -> Vec<(Scope, f64)> {
        self.extended.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn extensions(&self) -> usize {
        self.extended.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    fn extra(&self, scope: Scope) -> f64 {
        let extended = self.extended.lock().unwrap_or_else(PoisonError::into_inner);
        extended.iter().filter(|(of, _)| *of == scope).map(|(_, usd)| usd).sum()
    }

    pub fn record(&self, store: &Store, event: &EngineEvent, at: i64) {
        let cost = domain::budget::spent(event);
        if cost == Cost::default() {
            return;
        }
        self.run.lock().unwrap_or_else(PoisonError::into_inner).add(cost);
        let spent = self.spent_as(at, origin_of(event), cost);
        let hold = self.hold.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let kept = match hold {
            Some(hold) => store.record_spend_of(&hold, &spent),
            None => store.record_spend(&spent),
        };
        if let Err(error) = kept {
            tracing::warn!(%error, item = %self.item, "a run's spend could not be kept");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    pub since_ms: i64,
    pub resets_at: i64,
}

impl Month {
    pub fn of(now: &Zoned) -> Option<Self> {
        let first = now.date().first_of_month();
        let start = first.to_zoned(now.time_zone().clone()).ok()?;
        let next = first.checked_add(1.month()).ok()?.to_zoned(now.time_zone().clone()).ok()?;
        Some(Self { since_ms: start.timestamp().as_millisecond(), resets_at: next.timestamp().as_second() })
    }
}

pub fn budgets(
    store: &Store,
    ceilings: &Ceilings,
    charge: &Charge,
    command: &Command,
    month: Option<Month>,
) -> Vec<Budget> {
    let mut found = Vec::new();
    if let Some(limit_usd) = ceilings.run_of(&command.args["budgetUsd"], charge.agent_usd) {
        let limit_usd = limit_usd + charge.extra(Scope::Run);
        found.push(Budget { limit_usd, spent: charge.run_spent(), scope: Scope::Run, resets_at: None });
    }
    let Some(month) = month else { return found };
    for (scope, id) in
        [(Scope::Agent, &charge.agent), (Scope::Application, &charge.application), (Scope::Person, &charge.owner)]
    {
        let Some(limit_usd) = ceilings.of(scope).filter(|_| !id.is_empty()) else { continue };
        let spent = store.spent_since(month.since_ms, scope, id).unwrap_or_else(|error| {
            tracing::warn!(%error, scope = scope.word(), "the spend so far could not be read; the ceiling counts from zero");
            Cost::default()
        });
        found.push(Budget {
            limit_usd: limit_usd + charge.extra(scope),
            spent,
            scope,
            resets_at: Some(month.resets_at),
        });
    }
    found
}

#[cfg(test)]
#[path = "spend_tests.rs"]
mod tests;
