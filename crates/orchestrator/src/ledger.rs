use std::collections::{BTreeMap, BTreeSet};

use domain::effect::{Call, Effect, EffectOutcome, EffectRequest, IdempotencyKey};
use domain::workflow::{ItemId, WorkflowEvent};
use serde_json::Value;
use store::Store;

use crate::protocol::{journal_entry, kind_of};

#[derive(Debug, Clone, PartialEq)]
pub struct SignalRecord {
    pub kind: String,
    pub branch: String,
    pub step: Option<String>,
    pub attempt: u32,
    pub data: Value,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolution {
    pub outcome: EffectOutcome,
    pub at: i64,
    pub place: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pause {
    pub seq: u64,
    pub ask: String,
    pub from: i64,
    pub to: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listened {
    pub asked: i64,
    pub since: i64,
    pub taken: BTreeSet<String>,
    pub lost: Vec<(i64, Value)>,
}

#[derive(Debug, Clone, Copy)]
pub struct Read<'a> {
    pub call: &'a Call,
    pub value: &'a Value,
    pub asked: i64,
    pub answered: i64,
}

pub fn call_of(effect: &Effect) -> Option<&Call> {
    match effect {
        Effect::ConnectorCall(call) | Effect::WaitPoll { call, .. } => Some(call),
        _ => None,
    }
}

fn listens(request: &EffectRequest) -> Option<(&str, &Value)> {
    match &request.effect {
        Effect::WaitEvent { kind, filter, .. } => Some((kind, filter)),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ledger {
    pub start: i64,
    pub requested: BTreeMap<u64, EffectRequest>,
    pub resolved: BTreeMap<u64, Resolution>,
    pub order: Vec<u64>,
    pub progress: BTreeMap<u64, Value>,
    pub signals: BTreeMap<u64, SignalRecord>,
    pub requested_at: BTreeMap<u64, i64>,
    pub requested_place: BTreeMap<u64, u64>,
    pub pauses: Vec<Pause>,
    pub rewinds: u32,
    pub version: u64,
}

impl Ledger {
    pub fn load(store: &Store, item: &ItemId) -> store::Result<Ledger> {
        let mut ledger = Ledger::default();
        for (place, at, event) in store.timed_events(item, 0)? {
            ledger.apply(&event, at, place);
            ledger.version = place;
        }
        Ok(ledger)
    }

    fn apply(&mut self, event: &WorkflowEvent, at: i64, place: u64) {
        match event {
            WorkflowEvent::ItemCreated { .. } => self.start = at,
            WorkflowEvent::Signal { seq, kind, branch, step, attempt, data } => {
                let record = SignalRecord {
                    kind: kind.clone(),
                    branch: branch.clone(),
                    step: step.clone(),
                    attempt: *attempt,
                    data: data.clone(),
                    at,
                };
                self.signals.insert(*seq, record);
            }
            WorkflowEvent::EffectRequested(request) if self.settled(&request.key) => {}
            WorkflowEvent::EffectRequested(request) => {
                self.requested.insert(request.key.seq, request.clone());
                self.requested_at.insert(request.key.seq, at);
                self.requested_place.insert(request.key.seq, place);
            }
            WorkflowEvent::EffectResolved { key, outcome } => self.resolve(key, outcome, at, place),
            WorkflowEvent::EffectProgress { key, data } if self.current(key) => {
                self.pause(key.seq, &data["asks"], at);
                domain::workflow::merge_patch(self.progress.entry(key.seq).or_insert(Value::Null), data);
            }
            WorkflowEvent::Rewound { to, at } => self.rewind(to, *at),
            _ => {}
        }
    }

    fn current(&self, key: &IdempotencyKey) -> bool {
        self.requested.get(&key.seq).is_some_and(|request| &request.key == key)
    }

    fn settled(&self, key: &IdempotencyKey) -> bool {
        self.current(key) && self.resolved.contains_key(&key.seq)
    }

    fn pause(&mut self, seq: u64, asks: &Value, at: i64) {
        let open = |pause: &&mut Pause| pause.seq == seq && pause.to.is_none();
        match asks {
            Value::Null => self.pauses.iter_mut().filter(open).for_each(|pause| pause.to = Some(at)),
            Value::Object(changed) => {
                for (ask, value) in changed {
                    let known = self.pauses.iter_mut().filter(open).find(|pause| &pause.ask == ask);
                    match (known, value.is_null()) {
                        (Some(pause), true) => pause.to = Some(at),
                        (None, false) => self.pauses.push(Pause { seq, ask: ask.clone(), from: at, to: None }),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn resolve(&mut self, key: &IdempotencyKey, outcome: &EffectOutcome, at: i64, place: u64) {
        if !self.current(key) || self.resolved.contains_key(&key.seq) {
            return;
        }
        self.resolved.insert(key.seq, Resolution { outcome: outcome.clone(), at, place });
        self.order.push(key.seq);
    }

    pub fn applications(&self, original: &Value) -> serde_json::Map<String, Value> {
        self.signals
            .values()
            .filter(|signal| signal.kind == "step.started")
            .filter_map(|signal| {
                let step = signal.step.as_deref()?;
                let seen = signal.data.get("application").unwrap_or(original).clone();
                Some((format!("{}|{step}|{}", signal.branch, signal.attempt), seen))
            })
            .collect()
    }

    pub fn cut(&self, step: &str) -> Option<u64> {
        self.signals
            .iter()
            .rev()
            .find(|(_, signal)| signal.kind == "step.started" && signal.step.as_deref() == Some(step))
            .map(|(seq, _)| *seq)
    }

    pub fn cut_before(&self, step: &str, seq: u64) -> Option<u64> {
        self.signals
            .range(..=seq)
            .rev()
            .find(|(_, signal)| signal.kind == "step.started" && signal.step.as_deref() == Some(step))
            .map(|(seq, _)| *seq)
    }

    fn rewind(&mut self, to: &str, at: Option<u64>) {
        let Some(cut) = at.or_else(|| self.cut(to)) else { return };
        self.signals.retain(|seq, _| *seq < cut);
        self.requested.retain(|seq, _| *seq < cut);
        self.requested_at.retain(|seq, _| *seq < cut);
        self.requested_place.retain(|seq, _| *seq < cut);
        self.pauses.retain(|pause| pause.seq < cut);
        self.resolved.retain(|seq, _| *seq < cut);
        self.progress.retain(|seq, _| *seq < cut);
        self.order.retain(|seq| *seq < cut);
        self.rewinds += 1;
    }

    pub fn journal(&self) -> Vec<Value> {
        self.order
            .iter()
            .filter_map(|seq| {
                let request = self.requested.get(seq)?;
                let resolution = self.resolved.get(seq)?;
                Some(journal_entry(*seq, kind_of(&request.effect), &resolution.outcome, resolution.at))
            })
            .collect()
    }

    pub fn listened(&self, seq: u64, unheard: &BTreeSet<u64>, after: &[&str]) -> Option<Listened> {
        let (kind, filter) = listens(self.requested.get(&seq)?)?;
        let asked = *self.requested_at.get(&seq)?;
        let same: Vec<u64> = self
            .requested
            .range(..=seq)
            .filter(|(_, request)| listens(request) == Some((kind, filter)))
            .map(|(seq, _)| *seq)
            .collect();
        let first = *same.first()?;
        let opens = |request: &EffectRequest| matches!(&request.effect, Effect::ConnectorCall(call) if after.contains(&call.action.as_str()));
        let read = self.requested.range(..first).find(|(_, request)| opens(request));
        let since = *self.requested_at.get(&read.map_or(first, |(seq, _)| *seq))?;
        let before: Vec<u64> = same.into_iter().filter(|earlier| self.resolved_before(*earlier, seq)).collect();
        let (lost, heard): (Vec<u64>, Vec<u64>) = before.into_iter().partition(|earlier| unheard.contains(earlier));
        let id = |value: &Value| value["id"].as_str().map(str::to_owned);
        let taken: BTreeSet<String> = heard.into_iter().filter_map(|seq| id(self.value(seq)?)).collect();
        let lost = lost
            .into_iter()
            .filter_map(|seq| Some((self.resolved.get(&seq)?.at, self.value(seq)?.clone())))
            .filter(|(_, value)| id(value).is_none_or(|id| !taken.contains(&id)))
            .collect();
        Some(Listened { asked, since, taken, lost })
    }

    fn resolved_before(&self, earlier: u64, seq: u64) -> bool {
        earlier != seq
            && match (self.resolved.get(&earlier), self.requested_place.get(&seq)) {
                (Some(resolved), Some(asked)) => resolved.place < *asked,
                _ => false,
            }
    }

    pub fn reads_before(&self, seq: u64) -> Vec<Read<'_>> {
        let mut found: Vec<(u64, Read<'_>)> = self
            .requested
            .iter()
            .filter(|(earlier, _)| self.resolved_before(**earlier, seq))
            .filter_map(|(earlier, request)| {
                let (resolved, asked) = (self.resolved.get(earlier)?, *self.requested_at.get(earlier)?);
                let (call, value) = (call_of(&request.effect)?, self.value(*earlier)?);
                Some((resolved.place, Read { call, value, asked, answered: resolved.at }))
            })
            .collect();
        found.sort_by_key(|(place, _)| *place);
        found.into_iter().map(|(_, read)| read).collect()
    }

    pub fn unheard_answer(&self, seq: u64, unheard: &BTreeSet<u64>) -> Option<&Value> {
        let asked = self.requested.get(&seq)?;
        let human = |request: &EffectRequest| matches!(request.effect, Effect::WaitHuman { .. });
        let beside =
            |request: &EffectRequest| request.key.step == asked.key.step && request.key.attempt == asked.key.attempt;
        let (last, request) =
            self.requested.range(..seq).rev().find(|(_, request)| human(request) && beside(request))?;
        if request.effect != asked.effect {
            return None;
        }
        match self.resolved.get(last).map(|resolution| &resolution.outcome) {
            Some(EffectOutcome::Ok { value }) if unheard.contains(last) => Some(value),
            Some(EffectOutcome::Cancelled) => {
                self.progress.get(last).map(|kept| &kept[crate::answers::LATE]).filter(|value| !value.is_null())
            }
            _ => None,
        }
    }

    pub fn open(&self) -> impl Iterator<Item = &EffectRequest> {
        self.requested.values().filter(|request| !self.resolved.contains_key(&request.key.seq))
    }

    pub fn value(&self, seq: u64) -> Option<&Value> {
        match &self.resolved.get(&seq)?.outcome {
            EffectOutcome::Ok { value } => Some(value),
            _ => None,
        }
    }

    pub fn last_step(&self) -> Option<(String, String)> {
        self.signals
            .values()
            .rev()
            .find(|signal| signal.kind == "step.started")
            .and_then(|signal| Some((signal.step.clone()?, signal.branch.clone())))
    }

    pub fn step_type(&self, step: &str) -> Option<String> {
        self.signals
            .values()
            .rev()
            .find(|signal| signal.kind == "step.started" && signal.step.as_deref() == Some(step))
            .and_then(|signal| signal.data.get("type").and_then(Value::as_str).map(str::to_owned))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_ask_pauses_its_run_from_when_it_opens_until_it_is_answered_or_the_run_closes_them() {
        let key = IdempotencyKey::new("i1", "plan", None, 1, 1);
        let agent = Effect::AgentRun { agent: "planner".into(), input: Value::Null };
        let progress = |data: Value| WorkflowEvent::EffectProgress { key: key.clone(), data };
        let mut ledger = Ledger::default();
        ledger.apply(&WorkflowEvent::EffectRequested(EffectRequest::new(key.clone(), agent)), 0, 0);
        ledger.apply(&progress(json!({ "asks": { "a": { "since": 1 } } })), 10, 10);
        ledger.apply(&progress(json!({ "asks": { "a": { "since": 1 } } })), 15, 15);
        ledger.apply(&progress(json!({ "asks": { "a": null } })), 20, 20);
        ledger.apply(&progress(json!({ "asks": { "b": { "since": 2 } } })), 30, 30);
        ledger.apply(&progress(json!({ "asks": null })), 40, 40);
        let spans: Vec<_> = ledger.pauses.iter().map(|pause| (pause.ask.as_str(), pause.from, pause.to)).collect();
        assert_eq!(spans, [("a", 10, Some(20)), ("b", 30, Some(40))]);
    }

    fn request(ledger: &mut Ledger, seq: u64, effect: Effect, at: i64) -> IdempotencyKey {
        let key = IdempotencyKey::new("i1", "", None, seq, 1);
        ledger.apply(
            &WorkflowEvent::EffectRequested(EffectRequest::new(key.clone(), effect)),
            at,
            u64::try_from(at).expect("place"),
        );
        key
    }

    fn read(action: &str) -> Effect {
        Effect::ConnectorCall(domain::effect::Call {
            capability: crate::links::CAPABILITY.into(),
            action: action.into(),
            connection: None,
            args: json!({}),
            operation: None,
        })
    }

    fn waiting(step: &str) -> Effect {
        Effect::WaitEvent { kind: "item.step.finished".into(), filter: json!({ "step": step }), timeout: None }
    }

    const AFTER: [&str; 2] = [crate::links::GET, crate::links::UNCLAIMED];

    fn heard(ledger: &Ledger, seq: u64) -> Option<Listened> {
        ledger.listened(seq, &BTreeSet::new(), &AFTER)
    }

    fn open(asked: i64, since: i64, taken: &[&str]) -> Option<Listened> {
        Some(Listened { asked, since, taken: taken.iter().map(|id| (*id).to_owned()).collect(), lost: Vec::new() })
    }

    #[test]
    fn a_wait_listens_from_the_first_read_before_it_and_skips_what_an_equal_wait_took() {
        let mut ledger = Ledger::default();
        request(&mut ledger, 1, read(crate::links::UNCLAIMED), 10);
        request(&mut ledger, 2, read(crate::links::LINK), 20);
        let first = request(&mut ledger, 3, waiting("merge"), 30);
        assert_eq!(heard(&ledger, 3), open(30, 10, &[]));
        let outcome = EffectOutcome::Ok { value: json!({ "id": "a" }) };
        ledger.apply(&WorkflowEvent::EffectResolved { key: first, outcome }, 40, 40);
        request(&mut ledger, 4, waiting("merge"), 50);
        assert_eq!(heard(&ledger, 4), open(50, 10, &["a"]));
    }

    #[test]
    fn a_wait_with_no_read_before_it_listens_from_when_it_was_asked() {
        let mut ledger = Ledger::default();
        request(&mut ledger, 1, read(crate::links::LINK), 10);
        request(&mut ledger, 2, waiting("merge"), 30);
        assert_eq!(heard(&ledger, 2).map(|found| found.since), Some(30));
        assert_eq!(heard(&ledger, 1), None);
    }

    #[test]
    fn what_a_lost_wait_got_goes_to_the_next_equal_wait_unless_another_took_it() {
        let mut ledger = Ledger::default();
        let value = json!({ "id": "a" });
        let resolve = |ledger: &mut Ledger, key: IdempotencyKey, at: i64| {
            let outcome = EffectOutcome::Ok { value: json!({ "id": "a" }) };
            ledger.apply(&WorkflowEvent::EffectResolved { key, outcome }, at, u64::try_from(at).expect("place"));
        };
        let first = request(&mut ledger, 1, waiting("merge"), 10);
        resolve(&mut ledger, first, 20);
        request(&mut ledger, 2, waiting("merge"), 30);
        let unheard = BTreeSet::from([1]);
        let found = ledger.listened(2, &unheard, &AFTER).expect("listened");
        assert_eq!((found.lost, found.taken.len()), (vec![(20, value)], 0));
        let second = request(&mut ledger, 3, waiting("merge"), 40);
        resolve(&mut ledger, second, 50);
        request(&mut ledger, 4, waiting("merge"), 60);
        let found = ledger.listened(4, &unheard, &AFTER).expect("listened");
        assert_eq!((found.lost.len(), found.taken.len()), (0, 1));
        assert!(ledger.listened(2, &BTreeSet::new(), &AFTER).is_some_and(|found| found.taken.contains("a")));
    }

    #[test]
    fn two_things_at_the_same_instant_keep_the_order_of_the_log() {
        let mut ledger = Ledger::default();
        let first = request(&mut ledger, 1, waiting("merge"), 10);
        let event = WorkflowEvent::EffectRequested(EffectRequest::new(
            IdempotencyKey::new("i1", "", None, 2, 1),
            waiting("merge"),
        ));
        ledger.apply(&event, 20, 11);
        let outcome = EffectOutcome::Ok { value: json!({ "id": "a" }) };
        ledger.apply(&WorkflowEvent::EffectResolved { key: first, outcome }, 20, 12);
        assert!(heard(&ledger, 2).is_some_and(|found| found.taken.is_empty()), "taken only after the second wait");
    }

    #[test]
    fn an_answer_that_lost_goes_only_to_the_same_question_asked_again_right_after() {
        let question = |text: &str| Effect::WaitHuman { view: json!([text]), assign: None, sla: None };
        let mut ledger = Ledger::default();
        let key = request(&mut ledger, 1, question("deploy?"), 10);
        let outcome = EffectOutcome::Ok { value: json!({ "action": "yes" }) };
        ledger.apply(&WorkflowEvent::EffectResolved { key, outcome }, 20, 20);
        request(&mut ledger, 2, question("deploy?"), 30);
        let unheard = BTreeSet::from([1]);
        assert_eq!(ledger.unheard_answer(2, &unheard), Some(&json!({ "action": "yes" })));
        assert_eq!(ledger.unheard_answer(2, &BTreeSet::new()), None, "an answer the script took is not given twice");
        request(&mut ledger, 3, question("deploy?"), 40);
        assert_eq!(ledger.unheard_answer(3, &unheard), None, "another question came between");
        let mut other = ledger.clone();
        other.requested.remove(&2);
        request(&mut other, 3, question("roll back?"), 40);
        assert_eq!(other.unheard_answer(3, &unheard), None, "a different question");
    }
}
