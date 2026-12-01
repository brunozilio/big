use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use agent_engine::RunHandle;
use domain::effect::IdempotencyKey;
use domain::team::TeammateAsk;
use domain::workflow::{Assignee, ItemId, WorkItem, WorkflowEvent};
use domain::{AgentAsk, AskId, AskKind, Decision};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::events::OrchestratorEvent;
use crate::shared::Shared;

pub type SharedRun = Arc<Mutex<Box<dyn RunHandle>>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingAsk {
    pub item: ItemId,
    pub step: String,
    pub session: Option<String>,
    pub ask: AgentAsk,
    pub since: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assign: Option<Assignee>,
}

struct OpenAsk {
    pending: PendingAsk,
    key: IdempotencyKey,
    run: Option<SharedRun>,
    teammate: Option<(u64, TeammateAsk)>,
    restored: bool,
}

pub const HEARD: &str = "heard";

struct Early {
    ask: AskId,
    key: IdempotencyKey,
    kind: AskKind,
    decision: Decision,
}

impl OpenAsk {
    fn live(&self) -> bool {
        self.run.is_some() || self.teammate.is_some()
    }
}

#[derive(Default)]
pub struct Asks {
    open: Mutex<Vec<OpenAsk>>,
    early: Mutex<Vec<Early>>,
}

impl fmt::Debug for Asks {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Asks").field("open", &self.list().len()).finish()
    }
}

impl Asks {
    fn held(&self) -> std::sync::MutexGuard<'_, Vec<OpenAsk>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open(&self, pending: PendingAsk, key: IdempotencyKey, run: SharedRun) -> Vec<PendingAsk> {
        let mut open = self.held();
        let (replaced, kept): (Vec<OpenAsk>, Vec<OpenAsk>) = open.drain(..).partition(|known| {
            known.pending.ask.id == pending.ask.id
                || (known.restored && known.key == key && supersedes(&known.pending.ask.kind, &pending.ask.kind))
        });
        *open = kept;
        open.push(OpenAsk { pending, key, run: Some(run), teammate: None, restored: false });
        replaced.into_iter().map(|gone| gone.pending).collect()
    }

    pub fn open_teammate(&self, pending: PendingAsk, key: IdempotencyKey, client: u64, asked: TeammateAsk) -> bool {
        let mut open = self.held();
        if open.iter().any(|known| known.pending.ask.id == pending.ask.id) {
            return false;
        }
        open.push(OpenAsk { pending, key, run: None, teammate: Some((client, asked)), restored: false });
        true
    }

    pub fn restore(&self, pending: PendingAsk, key: IdempotencyKey) -> bool {
        let mut open = self.held();
        let fresh = !open.iter().any(|known| known.pending.ask.id == pending.ask.id);
        if fresh {
            open.push(OpenAsk { pending, key, run: None, teammate: None, restored: true });
        }
        fresh
    }

    pub fn find(&self, ask: &AskId) -> Option<(PendingAsk, IdempotencyKey, bool)> {
        let open = self.held();
        let known = open.iter().find(|known| &known.pending.ask.id == ask)?;
        Some((known.pending.clone(), known.key.clone(), known.live()))
    }

    fn of_item(&self, item: &ItemId) -> Vec<(AskId, IdempotencyKey, bool)> {
        let open = self.held();
        let own = open.iter().filter(|known| &known.pending.item == item);
        own.map(|known| (known.pending.ask.id.clone(), known.key.clone(), known.live())).collect()
    }

    fn keep_early(&self, early: Early) {
        let mut kept = self.early.lock().unwrap_or_else(PoisonError::into_inner);
        if !kept.iter().any(|known| known.ask == early.ask && known.key == early.key) {
            kept.push(early);
        }
    }

    pub fn attach(&self, key: &IdempotencyKey, run: &SharedRun) -> Vec<PendingAsk> {
        let mut open = self.held();
        let restored = open.iter_mut().filter(|known| &known.key == key && known.run.is_none());
        restored
            .map(|known| {
                known.run = Some(Arc::clone(run));
                known.pending.clone()
            })
            .collect()
    }

    pub fn close(&self, ask: &AskId) -> Option<PendingAsk> {
        let mut open = self.held();
        let at = open.iter().position(|known| &known.pending.ask.id == ask)?;
        Some(open.remove(at).pending)
    }

    pub fn list(&self) -> Vec<PendingAsk> {
        self.held().iter().map(|known| known.pending.clone()).collect()
    }

    pub fn count(&self, item: &ItemId) -> usize {
        self.held().iter().filter(|known| &known.pending.item == item).count()
    }

    pub fn asking(&self, item: &ItemId, step: &str) -> bool {
        self.held().iter().any(|known| &known.pending.item == item && known.pending.step == step)
    }

    pub fn plans(&self, item: &ItemId) -> usize {
        let planned = |known: &&OpenAsk| matches!(known.pending.ask.kind, domain::AskKind::Plan { .. });
        self.held().iter().filter(|known| &known.pending.item == item).filter(planned).count()
    }

    pub fn of_key(&self, key: &IdempotencyKey) -> Vec<PendingAsk> {
        self.held().iter().filter(|known| &known.key == key).map(|known| known.pending.clone()).collect()
    }

    pub fn forget(&self, key: &IdempotencyKey) -> Vec<PendingAsk> {
        let mut open = self.held();
        let (gone, kept): (Vec<OpenAsk>, Vec<OpenAsk>) = open.drain(..).partition(|known| &known.key == key);
        *open = kept;
        self.early.lock().unwrap_or_else(PoisonError::into_inner).retain(|early| &early.key != key);
        gone.into_iter().map(|known| known.pending).collect()
    }

    pub fn answer(&self, ask: &AskId, decision: &Decision, here: bool) -> Option<PendingAsk> {
        let known = {
            let mut open = self.held();
            let at = open.iter().position(|known| &known.pending.ask.id == ask)?;
            open.remove(at)
        };
        let OpenAsk { pending, key, run, teammate, restored } = known;
        let kind = pending.ask.kind.clone();
        if let Some((client, asked)) = &teammate
            && let Err(error) = agent_engine::team::lead_inbox::answer(*client, asked, decision)
        {
            tracing::warn!(%error, "a teammate's question could not be answered");
        }
        if let Some(run) = &run {
            run.lock().unwrap_or_else(PoisonError::into_inner).answer(ask, decision);
        }
        if restored && here {
            let early = Early { ask: ask.clone(), key: key.clone(), kind, decision: decision.clone() };
            self.keep_early(early);
        }
        Some(pending)
    }

    pub fn take_early(&self, key: &IdempotencyKey, kind: &AskKind) -> Option<(AskId, Decision)> {
        let mut early = self.early.lock().unwrap_or_else(PoisonError::into_inner);
        let at = early.iter().position(|found| &found.key == key && same_choices(&found.kind, kind))?;
        let taken = early.remove(at);
        Some((taken.ask, taken.decision))
    }
}

fn supersedes(old: &AskKind, new: &AskKind) -> bool {
    std::mem::discriminant(old) == std::mem::discriminant(new)
}

fn same_choices(old: &AskKind, new: &AskKind) -> bool {
    let labels = |question: &domain::Question| -> Vec<String> {
        question.options.iter().map(|choice| choice.label.clone()).collect()
    };
    match (old, new) {
        (AskKind::Questions(before), AskKind::Questions(after)) => {
            before.len() == after.len()
                && before.iter().zip(after).all(|(a, b)| a.multi == b.multi && labels(a) == labels(b))
        }
        _ => old == new,
    }
}

fn logged(item: &WorkItem) -> impl Iterator<Item = (PendingAsk, IdempotencyKey)> {
    let open = item.effects.values().filter(|entry| entry.outcome.is_none() && !item.is_ended());
    open.flat_map(|entry| {
        let listed = entry.progress["asks"].as_object().into_iter().flat_map(serde_json::Map::values);
        let read = listed.filter_map(|value| serde_json::from_value::<PendingAsk>(value.clone()).ok());
        read.map(|pending| (pending, entry.request.key.clone()))
    })
}

pub fn restore(shared: &Shared) -> crate::error::Result<()> {
    for item in shared.store.active_items()? {
        for (pending, key) in logged(&item) {
            shared.asks.restore(pending, key);
        }
    }
    Ok(())
}

enum Told {
    Open,
    Gone,
    Answered(Decision),
}

fn told(item: &WorkItem, ask: &AskId, key: &IdempotencyKey, live: bool) -> Told {
    let entry = item.effects.get(&key.to_string()).filter(|entry| entry.outcome.is_none() && !item.is_ended());
    let Some(entry) = entry else { return Told::Gone };
    let record = &entry.progress["answered"][ask.0.as_str()];
    if let Ok(decision) = serde_json::from_value(record["decision"].clone()) {
        return Told::Answered(decision);
    }
    let open = !entry.progress["asks"][ask.0.as_str()].is_null();
    if open || live { Told::Open } else { Told::Gone }
}

pub fn refresh(shared: &Shared, item: &WorkItem) {
    for (ask, key, live) in shared.asks.of_item(&item.id) {
        match told(item, &ask, &key, live) {
            Told::Open => continue,
            Told::Gone => drop(shared.asks.close(&ask)),
            Told::Answered(decision) => {
                shared.asks.answer(&ask, &decision, shared.running(&item.id));
                if live {
                    heard(shared, &item.id, &key, &ask);
                }
            }
        }
        shared.emit(OrchestratorEvent::AskClosed { item: item.id.clone(), ask });
    }
    for (pending, key) in logged(item) {
        if shared.asks.restore(pending.clone(), key) {
            let PendingAsk { item, step, session, ask, .. } = pending;
            shared.emit(OrchestratorEvent::Asked { item, step, session, ask });
        }
    }
}

pub fn heard(shared: &Shared, item: &ItemId, key: &IdempotencyKey, ask: &AskId) {
    let data = json!({ "answered": { ask.0.clone(): { HEARD: true } } });
    let progress = WorkflowEvent::EffectProgress { key: key.clone(), data };
    let kept = shared.append_if(item, |state| {
        let entry = state.effects.get(&key.to_string())?;
        let record = &entry.progress["answered"][ask.0.as_str()];
        (record.is_object() && record[HEARD].is_null()).then(|| vec![progress.clone()])
    });
    if let Err(error) = kept {
        tracing::warn!(%error, %item, "that an answer reached its run could not be kept");
    }
}

pub fn adopt(shared: &Shared, item: &WorkItem) {
    for (pending, key) in logged(item) {
        shared.asks.restore(pending, key);
    }
    for entry in item.effects.values().filter(|entry| entry.outcome.is_none()) {
        let Some(answered) = entry.progress["answered"].as_object() else { continue };
        for (ask, record) in answered.iter().filter(|(_, record)| record[HEARD].is_null()) {
            let kind = serde_json::from_value(record["kind"].clone());
            let decision = serde_json::from_value(record["decision"].clone());
            let (Ok(kind), Ok(decision)) = (kind, decision) else { continue };
            let (ask, key) = (AskId(ask.clone()), entry.request.key.clone());
            shared.asks.keep_early(Early { ask, key, kind, decision });
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::{Choice, Question};

    use super::*;

    fn asked(description: &str, labels: &[&str]) -> AskKind {
        let options =
            labels.iter().map(|label| Choice { label: (*label).into(), description: description.into() }).collect();
        AskKind::Questions(vec![Question { header: "Escopo".into(), text: description.into(), options, multi: false }])
    }

    fn key() -> IdempotencyKey {
        IdempotencyKey { item: "i".into(), step: "plan".into(), branch: None, seq: 9, attempt: 0 }
    }

    fn restored(asks: &Asks, kind: AskKind) -> AskId {
        let id = AskId("ask-old".into());
        let pending = PendingAsk {
            item: ItemId::default(),
            step: "plan".into(),
            session: None,
            ask: AgentAsk { id: id.clone(), kind },
            since: 0,
            assign: None,
        };
        asks.restore(pending, key());
        id
    }

    #[test]
    fn an_early_answer_reaches_the_question_asked_again_in_other_words() {
        let asks = Asks::default();
        let id = restored(&asks, asked("devolver o valor", &["Simples", "Cadeia"]));
        let decision = Decision::Answer(vec![vec![0]]);
        assert!(asks.answer(&id, &decision, true).is_some());
        assert_eq!(asks.take_early(&key(), &asked("devolver valor", &["Simples", "Cadeia"])), Some((id, decision)));
    }

    #[test]
    fn an_early_answer_is_not_given_to_a_question_with_other_choices() {
        let asks = Asks::default();
        let id = restored(&asks, asked("x", &["Simples", "Cadeia"]));
        assert!(asks.answer(&id, &Decision::Answer(vec![vec![0]]), true).is_some());
        assert_eq!(asks.take_early(&key(), &asked("x", &["Cadeia", "Simples"])), None);
    }

    struct EndsWhenAnswered(Arc<Asks>);

    impl RunHandle for EndsWhenAnswered {
        fn cancel(&mut self) {}

        fn answer(&mut self, _ask: &AskId, _decision: &Decision) {
            self.0.forget(&key());
        }
    }

    #[test]
    fn a_run_that_ends_the_moment_it_is_answered_still_counts_the_answer() {
        let asks = Arc::new(Asks::default());
        let id = AskId("ask-1".into());
        let pending = PendingAsk {
            item: ItemId::default(),
            step: "plan".into(),
            session: None,
            ask: AgentAsk { id: id.clone(), kind: AskKind::Plan { plan: "p".into() } },
            since: 0,
            assign: None,
        };
        let run: SharedRun = Arc::new(Mutex::new(Box::new(EndsWhenAnswered(Arc::clone(&asks)))));
        asks.open(pending, key(), run);
        let answered = asks.answer(&id, &Decision::Approve(domain::PermissionMode::Auto), true);
        assert_eq!(answered.map(|answered| answered.ask.id), Some(id));
        assert!(asks.list().is_empty());
    }

    #[test]
    fn a_question_asked_again_supersedes_the_restored_one_but_not_a_plan() {
        let question = asked("a", &["Simples"]);
        assert!(supersedes(&question, &asked("b", &["Outra"])));
        assert!(!supersedes(&question, &AskKind::Plan { plan: "p".into() }));
    }
}
