use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::EngineEvent;
use crate::billing::{Cost, ModelUsage};
use crate::origin::Origin;
use crate::models::usage_runs::{RunTally, RunUsage};

pub const UNKNOWN: &str = "unknown";
pub const WAY: char = '/';

pub fn provider_of(key: &str) -> &str {
    key.split_once(WAY).map_or(key, |(provider, _)| provider)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tally {
    pub cost: Cost,
    pub tokens: u64,
    pub calls: u64,
    pub prompt: u64,
    pub cache_read: u64,
}

impl Tally {
    pub(crate) fn add(&mut self, usage: &ModelUsage) {
        self.cost.add(Cost::of(usage));
        self.tokens += usage.input + usage.output + usage.cache_read + usage.cache_write;
        self.calls += 1;
        self.prompt += usage.input + usage.cache_read + usage.cache_write;
        self.cache_read += usage.cache_read;
    }

    pub fn cache_hit_rate(&self) -> Option<f64> {
        hit_rate(self.cache_read, self.prompt)
    }
}

fn hit_rate(read: u64, prompt: u64) -> Option<f64> {
    (prompt > 0).then(|| read as f64 / prompt as f64)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub cost: Cost,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub calls: u64,
    pub sessions: u64,
}

impl Totals {
    pub fn cache_hit_rate(&self) -> Option<f64> {
        hit_rate(self.cache_read, self.input + self.cache_read + self.cache_write)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DayUsage {
    pub date: String,
    pub tally: Tally,
    pub by_provider: BTreeMap<String, f64>,
    pub by_model: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ranked {
    pub id: String,
    pub tally: Tally,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccountRanked {
    pub provider: String,
    pub account: String,
    pub tally: Tally,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageReport {
    pub totals: Totals,
    pub daily: Vec<DayUsage>,
    pub by_provider: Vec<Ranked>,
    pub by_model: Vec<Ranked>,
    pub by_account: Vec<AccountRanked>,
    pub by_agent: Vec<Ranked>,
    pub by_origin: Vec<(Origin, Tally)>,
    pub by_run: Vec<RunUsage>,
    pub by_item: BTreeMap<String, Cost>,
    pub unattributed: Tally,
    pub names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct UsageTally {
    known: Vec<String>,
    totals: Totals,
    daily: Vec<DayUsage>,
    sessions: BTreeSet<String>,
    providers: BTreeMap<String, Tally>,
    models: BTreeMap<String, Tally>,
    accounts: BTreeMap<(String, String), Tally>,
    agent_of: HashMap<String, String>,
    agents: BTreeMap<String, Tally>,
    origins: BTreeMap<Origin, Tally>,
    runs: RunTally,
    items: BTreeMap<String, Cost>,
    unattributed: Tally,
    names: BTreeMap<String, String>,
}

impl UsageTally {
    pub fn new(window: &[String], known: &[&str]) -> Self {
        Self {
            known: known.iter().map(|id| (*id).to_owned()).collect(),
            daily: window.iter().map(|date| DayUsage { date: date.clone(), ..DayUsage::default() }).collect(),
            ..Self::default()
        }
    }

    pub fn with_agents(self, agent_of: HashMap<String, String>) -> Self {
        Self { agent_of, ..self }
    }

    pub fn add(&mut self, session: &str, date: &str, event: &EngineEvent) {
        match event {
            EngineEvent::Usage(usage) => self.used(session, date, usage, None),
            EngineEvent::AgentSpawned { index, kind, summary, .. } => {
                self.runs.spawned(session, *index, kind, summary);
            }
            EngineEvent::AgentEvent { index, event } => {
                if let Some(usage) = spent_in(event) {
                    self.used(session, date, usage, Some(*index));
                }
            }
            _ => {}
        }
    }

    fn used(&mut self, session: &str, date: &str, usage: &ModelUsage, lane: Option<usize>) {
        let Some(day) = self.daily.iter_mut().find(|day| day.date == date) else {
            return;
        };
        let (provider, model) = served(usage, &self.known);
        let grouped = match usage.way_name() {
            Some(name) if !usage.way_key().is_empty() => {
                let key = format!("{provider}{WAY}{}", usage.way_key());
                self.names.insert(key.clone(), name.to_owned());
                key
            }
            _ => provider.clone(),
        };
        let cost = Cost::of(usage);
        day.tally.add(usage);
        *day.by_provider.entry(grouped.clone()).or_default() += cost.known_usd();
        *day.by_model.entry(model.clone()).or_default() += cost.known_usd();
        self.totals.cost.add(cost);
        self.totals.input += usage.input;
        self.totals.output += usage.output;
        self.totals.cache_read += usage.cache_read;
        self.totals.cache_write += usage.cache_write;
        self.totals.calls += 1;
        self.sessions.insert(session.to_owned());
        self.providers.entry(grouped).or_default().add(usage);
        self.models.entry(model).or_default().add(usage);
        self.accounts.entry((provider, usage.account.clone())).or_default().add(usage);
        self.origins.entry(usage.attribution.origin).or_default().add(usage);
        self.runs.used(session, self.agent_of.get(session), lane, usage);
        if let Some(item) = &usage.attribution.item {
            self.items.entry(item.clone()).or_default().add(cost);
        }
        match self.agent_of.get(session) {
            Some(agent) => self.agents.entry(agent.clone()).or_default().add(usage),
            None if usage.attribution.item.is_none() => self.unattributed.add(usage),
            None => {}
        }
    }

    pub fn report(self) -> UsageReport {
        let ranked = |tallies: BTreeMap<String, Tally>| {
            let mut ranked: Vec<Ranked> = tallies.into_iter().map(|(id, tally)| Ranked { id, tally }).collect();
            ranked.sort_by(|a, b| ranking(&a.tally, &b.tally));
            ranked
        };
        let mut by_account: Vec<AccountRanked> = self
            .accounts
            .into_iter()
            .map(|((provider, account), tally)| AccountRanked { provider, account, tally })
            .collect();
        by_account.sort_by(|a, b| ranking(&a.tally, &b.tally));
        let mut by_origin: Vec<(Origin, Tally)> = self.origins.into_iter().collect();
        by_origin.sort_by(|a, b| ranking(&a.1, &b.1));
        UsageReport {
            totals: Totals { sessions: self.sessions.len() as u64, ..self.totals },
            daily: self.daily,
            by_provider: ranked(self.providers),
            by_model: ranked(self.models),
            by_account,
            by_agent: ranked(self.agents),
            by_origin,
            by_run: self.runs.report(),
            by_item: self.items,
            unattributed: self.unattributed,
            names: self.names,
        }
    }
}

fn spent_in(event: &EngineEvent) -> Option<&ModelUsage> {
    match event {
        EngineEvent::Usage(usage) => Some(usage),
        EngineEvent::AgentEvent { event, .. } => spent_in(event),
        _ => None,
    }
}

pub(crate) fn ranking(a: &Tally, b: &Tally) -> std::cmp::Ordering {
    b.cost.known_micros.cmp(&a.cost.known_micros).then(b.calls.cmp(&a.calls))
}

fn served(usage: &ModelUsage, known: &[String]) -> (String, String) {
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    let route = crate::routing::route(&usage.model, &known);
    let provider = match (usage.provider.trim(), route.provider) {
        ("", Some(prefix)) => prefix,
        ("", None) => UNKNOWN,
        (recorded, _) => recorded,
    };
    (provider.to_owned(), route.model.to_owned())
}

#[cfg(test)]
#[path = "usage_report_tests.rs"]
mod tests;
