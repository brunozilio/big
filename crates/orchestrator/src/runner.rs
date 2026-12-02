use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use domain::effect::{Effect, EffectOutcome, EffectRequest, IdempotencyKey};
use domain::workflow::{Delivered, ItemId, StepState, WorkItem, WorkflowEvent};
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio::task::AbortHandle;

use crate::activation::Script;
use crate::capacity::{self, Seat};
use crate::children;
use crate::effects::{Launch, launch};
use crate::error::{Error, Result};
use crate::events::{OrchestratorEvent, Wake};
use crate::ledger::Ledger;
use crate::ownership::{self, Owned, Place, Taken};
use crate::protocol::{AGENT, Activated, CHILD, Command, Signal, WAIT_HUMAN, kind_of};
use crate::rewind;
use crate::shared::{Shared, now_ms};
use crate::started::asked_again;
use crate::views::item_json;

const QUIET: Duration = Duration::from_secs(10);
const TURN_TRIES: u32 = 20;
const TURN_AGAIN: Duration = Duration::from_millis(100);
const CONTENT_AGAIN: Duration = Duration::from_secs(1);
const CONTENT_TRIES: u32 = 20;
const UNREADY: u32 = 3;
const UNREADY_AGAIN: Duration = Duration::from_secs(25);
const GOES_ON: Duration = Duration::from_secs(5);
const SEAT_AGAIN: Duration = Duration::from_millis(300);
const QUIET_POLL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turned {
    Waits,
    Again,
    Ended,
    Queued,
}

struct Inflight {
    key: IdempotencyKey,
    tasks: Vec<AbortHandle>,
    works: bool,
}

struct Permit {
    _local: OwnedSemaphorePermit,
    _place: Option<Place>,
    _seat: Seat,
}

pub struct Runner {
    shared: Arc<Shared>,
    id: ItemId,
    generation: u64,
    owned: Option<Owned>,
    wakes: mpsc::UnboundedReceiver<Wake>,
    inflight: HashMap<u64, Inflight>,
    ending: Vec<AbortHandle>,
    blocked: BTreeMap<u64, u64>,
    permit: Option<Permit>,
    realigned: BTreeSet<String>,
    yields: bool,
    listed: bool,
    worked: Option<tokio::time::Instant>,
    unready: u32,
}

pub fn ensure(shared: &Arc<Shared>, item: &ItemId) {
    if shared.running(item) {
        shared.wake(item, Wake::Poke);
        return;
    }
    if shared.token.is_cancelled() || shared.ownership.closed() {
        return;
    }
    if shared.store.item(item).is_err_and(|error| error.unreadable()) {
        return;
    }
    let owned = match ownership::take(shared, item) {
        Ok(Taken::Alone) => None,
        Ok(Taken::Owned(owned)) => Some(owned),
        Ok(Taken::Elsewhere) => return,
        Err(error) => {
            tracing::warn!(%error, %item, "the claim of an item could not be asked for");
            return;
        }
    };
    run(shared, item, owned);
}

fn run(shared: &Arc<Shared>, item: &ItemId, owned: Option<Owned>) {
    let Some((generation, wakes)) = shared.register(item) else {
        shared.wake(item, Wake::Poke);
        return;
    };
    if owned.is_some()
        && let Ok(state) = shared.item(item)
    {
        crate::asks::adopt(shared, &state);
    }
    let fence = owned.as_ref().map(|owned| Arc::clone(&owned.claim));
    let runner = Runner {
        shared: Arc::clone(shared),
        id: item.clone(),
        generation,
        owned,
        wakes,
        inflight: HashMap::new(),
        ending: Vec::new(),
        blocked: BTreeMap::new(),
        permit: None,
        realigned: BTreeSet::new(),
        yields: false,
        listed: true,
        worked: None,
        unready: 0,
    };
    tokio::spawn(store::fence::within(fence, runner.run()));
}

pub fn leave(shared: &Arc<Shared>, item: &ItemId, generation: u64) {
    shared.unregister(item, generation);
    if shared.item(item).is_ok_and(|state| !state.is_ended()) {
        ensure(shared, item);
    }
}

async fn quiet(tasks: &[AbortHandle], working: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + QUIET;
    let busy = || tasks.iter().any(|task| !task.is_finished()) || working();
    while busy() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(QUIET_POLL).await;
    }
}

fn waiting(state: &WorkItem, step: Option<(&str, &str)>) -> Option<WorkflowEvent> {
    let (step, branch) = step?;
    let run = state.step(step, Some(branch)).filter(|run| run.state != StepState::WaitingHuman)?;
    Some(WorkflowEvent::StepFinished {
        step: step.to_owned(),
        branch: Some(branch.to_owned()),
        state: StepState::WaitingHuman,
        output: run.output.clone(),
    })
}

fn impeded(state: &WorkItem, reason: &str) -> Option<WorkflowEvent> {
    let known = state.impediment.as_ref().is_some_and(|found| found.reason.as_deref() == Some(reason));
    (!known).then(|| WorkflowEvent::ImpedimentSet { on: true, reason: Some(reason.to_owned()) })
}

pub fn block(shared: &Shared, item: &ItemId, key: &IdempotencyKey, reason: &str) -> Result<()> {
    let timeout = crate::shared::timeout_timer(key);
    let branch = key.branch.clone().unwrap_or_default();
    shared.append_if(item, |state| {
        let fired = state.timers.contains_key(&timeout).then(|| WorkflowEvent::TimerFired { id: timeout.clone() });
        let rest = [impeded(state, reason), waiting(state, Some((&key.step, &branch)))];
        let events: Vec<WorkflowEvent> = fired.into_iter().chain(rest.into_iter().flatten()).collect();
        (!events.is_empty()).then_some(events)
    })?;
    Ok(())
}

fn park(shared: &Shared, item: &ItemId, ledger: &Ledger, reason: &str) -> Result<()> {
    let last = ledger.last_step();
    let step = last.as_ref().map(|(step, branch)| (step.as_str(), branch.as_str()));
    shared.append_if(item, |state| {
        let events: Vec<WorkflowEvent> = [impeded(state, reason), waiting(state, step)].into_iter().flatten().collect();
        (!events.is_empty()).then_some(events)
    })?;
    Ok(())
}

fn signal_events(signal: &Signal) -> Vec<WorkflowEvent> {
    let data = Value::Object(signal.data.clone());
    let mut events = vec![WorkflowEvent::Signal {
        seq: signal.seq,
        kind: signal.kind.clone(),
        branch: signal.branch.clone(),
        step: signal.step.clone(),
        attempt: signal.attempt,
        data: data.clone(),
    }];
    let Some(step) = signal.step.clone() else { return events };
    let branch = Some(signal.branch.clone());
    match signal.kind.as_str() {
        "step.started" => events.push(WorkflowEvent::StepStarted { step, branch }),
        "step.finished" => {
            let state = match data["outcome"].as_str() {
                Some("failed" | "goto") => StepState::Failed,
                Some("cancelled" | "skipped") => StepState::Skipped,
                _ => StepState::Passed,
            };
            events.push(WorkflowEvent::StepFinished { step, branch, state, output: data["data"].clone() });
        }
        _ => {}
    }
    events
}

impl Runner {
    async fn run(mut self) {
        let token = self.shared.token.clone();
        let lost = self.owned.as_ref().map(|owned| owned.lost.clone()).unwrap_or_default();
        tokio::select! {
            biased;
            () = token.cancelled() => {}
            () = lost.cancelled() => {}
            () = self.looped() => {}
        }
        self.abort_all();
        self.shared.capacity.arrived(&self.id);
        let stopping = token.is_cancelled() || lost.is_cancelled();
        let others = usize::from(self.owned.is_some());
        let working = || stopping && self.shared.ownership.working_for(&self.id) > others;
        quiet(&std::mem::take(&mut self.ending), working).await;
        crate::places::all_left(&self.shared, &self.id, self.shared.config.places.drain).await;
        if lost.is_cancelled()
            && let Ok(state) = self.shared.item(&self.id)
        {
            crate::asks::refresh(&self.shared, &state);
        }
        if let Some(owned) = self.owned.take() {
            let (shared, id) = (Arc::clone(&self.shared), self.id.clone());
            let _ = tokio::task::spawn_blocking(move || ownership::disown(&shared, &id, &owned)).await;
        }
        if token.is_cancelled() || lost.is_cancelled() || self.yields {
            self.shared.unregister(&self.id, self.generation);
        } else {
            leave(&self.shared, &self.id, self.generation);
        }
    }

    async fn looped(&mut self) {
        let mut tried = 0;
        let mut behind = 0;
        loop {
            let turned = self.turn().await;
            if matches!(turned, Ok(Turned::Waits | Turned::Ended)) {
                self.unlisted();
            }
            match turned {
                Ok(Turned::Waits) => (tried, behind) = (0, 0),
                Ok(Turned::Queued) => {
                    self.yields = true;
                    break;
                }
                Ok(Turned::Again) => continue,
                Ok(Turned::Ended) => break,
                Err(error) if error.lost() => return,
                Err(Error::Content(reason)) => {
                    behind += 1;
                    match self.waited(behind, &reason).await {
                        true => continue,
                        false => break,
                    }
                }
                Err(error @ (Error::Store(_) | Error::Contended(_))) if tried < TURN_TRIES => {
                    tried += 1;
                    tracing::warn!(%error, item = %self.id, tried, "the store did not answer an activation; it goes again");
                    tokio::time::sleep(TURN_AGAIN.saturating_mul(tried)).await;
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%error, item = %self.id, "an activation failed");
                    if let Ok(ledger) = Ledger::load(&self.shared.store, &self.id) {
                        let _ = park(&self.shared, &self.id, &ledger, &error.to_string());
                    }
                }
            }
            let Some(wake) = self.wakes.recv().await else { break };
            self.take(wake);
            while let Ok(wake) = self.wakes.try_recv() {
                self.take(wake);
            }
        }
    }

    fn unlisted(&mut self) {
        self.shared.capacity.arrived(&self.id);
        if !self.listed || self.owned.is_none() {
            return;
        }
        match self.shared.store.dequeue_item(&self.id) {
            Ok(()) => self.listed = false,
            Err(error) => {
                tracing::warn!(%error, item = %self.id, "an item that no longer waits is still listed as waiting")
            }
        }
    }

    async fn waited(&mut self, behind: u32, reason: &str) -> bool {
        let circuit = format!("content:{}", self.id);
        if !self.shared.breaker_allow(&circuit) {
            self.yields = true;
            return false;
        }
        tracing::warn!(reason, item = %self.id, behind, "the content of an item is not here yet; it goes again");
        if behind >= CONTENT_TRIES {
            self.shared.breaker_trip(&circuit, domain::effect::ErrorClass::Transient);
        }
        self.yields = behind >= CONTENT_TRIES && self.owned.is_some() && self.inflight.is_empty();
        !self.yields && self.paused(CONTENT_AGAIN).await
    }

    async fn paused(&mut self, pause: Duration) -> bool {
        let until = tokio::time::Instant::now() + pause;
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(until) => return true,
                wake = self.wakes.recv() => match wake {
                    Some(wake) => self.take(wake),
                    None => return false,
                },
            }
        }
    }

    fn take(&mut self, wake: Wake) {
        match wake {
            Wake::Poke => {}
            Wake::Blocked(seq) => {
                if let Some(known) = self.inflight.get(&seq) {
                    known.tasks.iter().for_each(AbortHandle::abort);
                }
                let state = self.shared.item(&self.id).ok();
                let entry = self
                    .inflight
                    .get(&seq)
                    .and_then(|known| state.as_ref().and_then(|state| state.effects.get(&known.key.to_string())));
                self.blocked.insert(seq, entry.map_or(0, |entry| asked_again(&entry.progress)));
            }
            Wake::Rerun => {
                for (seq, _) in std::mem::take(&mut self.blocked) {
                    self.drop_inflight(seq);
                }
            }
        }
    }

    fn drop_inflight(&mut self, seq: u64) {
        self.blocked.remove(&seq);
        if let Some(gone) = self.inflight.remove(&seq) {
            gone.tasks.iter().for_each(AbortHandle::abort);
            self.ending.retain(|task| !task.is_finished());
            self.ending.extend(gone.tasks);
            self.shared.forget_waits(&self.id, Some(&gone.key));
            self.shared.asks.forget(&gone.key);
        }
        if !self.inflight.values().any(|known| known.works) {
            let worked = self.permit.take().map(|_| tokio::time::Instant::now());
            self.worked = worked.or(self.worked);
        }
    }

    fn abort_all(&mut self) {
        let seqs: Vec<u64> = self.inflight.keys().copied().collect();
        seqs.into_iter().for_each(|seq| self.drop_inflight(seq));
        self.shared.forget_waits(&self.id, None);
    }

    async fn turn(&mut self) -> Result<Turned> {
        let item = self.shared.item(&self.id)?;
        if item.is_ended() {
            self.close(&item)?;
            return Ok(Turned::Ended);
        }
        children::sweep(&self.shared, &self.id, &Ledger::load(&self.shared.store, &self.id)?)?;
        let ledger = Ledger::load(&self.shared.store, &self.id)?;
        self.settle(&ledger);
        if let Err(failure) = crate::places::repository::prepared(&self.shared, &item).await {
            return self.unprepared(&ledger, &failure.text());
        }
        self.unready = 0;
        let activated = match self.activate(&item, &ledger).await {
            Ok(activated) => activated,
            Err(Error::Script(reason)) => {
                let text = crate::texts::not_loaded(crate::texts::of_item(&self.shared, &self.id), &reason);
                park(&self.shared, &self.id, &ledger, &text)?;
                return Ok(Turned::Waits);
            }
            Err(other) => return Err(other),
        };
        if activated.state != "nondeterministic" {
            self.shared.breaker_clear(&format!("content:{}", self.id));
            if !self.record(item.version, &ledger, &activated.signals)? {
                return Ok(Turned::Again);
            }
            self.cancel(&ledger, &activated.cancel)?;
        }
        match activated.state.as_str() {
            "running" => {
                let unheard = activated.dropped.into_iter().chain(activated.cancel).collect();
                self.start(item.version, &ledger, activated.pending, &unheard).await
            }
            "completed" | "cancelled" => {
                self.shared.breaker_clear(&format!("realign:{}", self.id));
                let ending = if activated.state == "completed" {
                    WorkflowEvent::Finished { output: activated.result, delivered: self.delivered()? }
                } else {
                    WorkflowEvent::Cancelled { reason: activated.reason.unwrap_or_default() }
                };
                let Some(ended) = self.shared.append_since(&self.id, item.version, &[ending])? else {
                    return Ok(Turned::Again);
                };
                self.close(&ended)?;
                Ok(Turned::Ended)
            }
            "nondeterministic" => self.realign(&ledger, &activated.error).await,
            _ => {
                let message = activated.error["message"].as_str().unwrap_or_default();
                let text = crate::texts::failed(crate::texts::of_item(&self.shared, &self.id), message);
                park(&self.shared, &self.id, &ledger, &text)?;
                Ok(Turned::Waits)
            }
        }
    }

    fn unprepared(&mut self, ledger: &Ledger, reason: &str) -> Result<Turned> {
        self.unready += 1;
        tracing::warn!(item = %self.id, tried = self.unready, reason, "the repositories of an item are not on this server");
        if self.unready >= UNREADY {
            self.unready = 0;
            park(&self.shared, &self.id, ledger, reason)?;
            return Ok(Turned::Waits);
        }
        let (shared, id) = (Arc::clone(&self.shared), self.id.clone());
        self.shared.spawn(async move {
            tokio::time::sleep(UNREADY_AGAIN).await;
            shared.wake(&id, Wake::Poke);
        });
        Ok(Turned::Waits)
    }

    fn delivered(&self) -> Result<Option<Delivered>> {
        let item = self.shared.item(&self.id)?;
        let output = self.shared.script_for(&item).ok().and_then(|script| script.output.clone());
        Ok(output.and_then(|output| output.deliver(&item.steps, now_ms())))
    }

    async fn activate(&self, item: &WorkItem, ledger: &Ledger) -> Result<Activated> {
        let shared = Arc::clone(&self.shared);
        let owner = item.clone();
        let mut activation = json!({
            "item": item_json(item),
            "application": crate::application::current(&self.shared.store, &item.input),
            "seen": ledger.applications(&item.input["application"]),
            "journal": ledger.journal(),
            "start": ledger.start,
            "seed": item.id.as_str(),
        });
        tokio::task::spawn_blocking(move || {
            let script = shared.script_run(&owner)?;
            run_script(&script, &mut activation)
        })
        .await
        .map_err(|error| Error::Script(error.to_string()))?
    }

    async fn realign(&mut self, ledger: &Ledger, error: &Value) -> Result<Turned> {
        let diverged = error["seq"].as_u64().and_then(|seq| ledger.requested.get(&seq));
        let found = diverged.and_then(|request| {
            let step = request.key.step.clone();
            ledger.cut_before(&step, request.key.seq).map(|cut| (step, cut))
        });
        let circuit = format!("realign:{}", self.id);
        if !self.shared.breaker_allow(&circuit) {
            let reason =
                crate::texts::workflow_changed(crate::texts::of_item(&self.shared, &self.id), "realign paused");
            park(&self.shared, &self.id, ledger, &reason)?;
            return Ok(Turned::Waits);
        }
        if let Some((step, cut)) = found.filter(|(step, _)| self.realigned.insert(step.clone())) {
            tracing::info!(item = %self.id, %step, "the workflow code changed; the step runs again with it");
            self.shared.breaker_trip(&circuit, domain::effect::ErrorClass::Transient);
            rewind::rewind_at(&self.shared, &self.id, ledger, &step, cut).await?;
            return Ok(Turned::Waits);
        }
        let message = error["message"].as_str().unwrap_or_default();
        let reason = crate::texts::workflow_changed(crate::texts::of_item(&self.shared, &self.id), message);
        park(&self.shared, &self.id, ledger, &reason)?;
        Ok(Turned::Waits)
    }

    fn settle(&mut self, ledger: &Ledger) {
        let done: Vec<u64> = self
            .inflight
            .iter()
            .filter(|(seq, known)| {
                ledger.resolved.contains_key(seq)
                    || ledger.requested.get(seq).is_none_or(|request| request.key != known.key)
            })
            .map(|(seq, _)| *seq)
            .collect();
        done.into_iter().for_each(|seq| self.drop_inflight(seq));
        let asked = |seq: &u64| ledger.progress.get(seq).map_or(0, asked_again);
        let again: Vec<u64> =
            self.blocked.iter().filter(|(seq, before)| asked(seq) > **before).map(|(seq, _)| *seq).collect();
        again.into_iter().for_each(|seq| self.drop_inflight(seq));
    }

    fn record(&self, basis: u64, ledger: &Ledger, signals: &[Signal]) -> Result<bool> {
        let events: Vec<WorkflowEvent> =
            signals.iter().filter(|signal| !ledger.signals.contains_key(&signal.seq)).flat_map(signal_events).collect();
        Ok(events.is_empty() || self.shared.append_since(&self.id, basis, &events)?.is_some())
    }

    fn cancel(&mut self, ledger: &Ledger, cancel: &[u64]) -> Result<()> {
        for seq in cancel {
            self.drop_inflight(*seq);
            let Some(request) = ledger.requested.get(seq).filter(|_| !ledger.resolved.contains_key(seq)) else {
                continue;
            };
            if kind_of(&request.effect) == CHILD {
                crate::api::cancel_item(
                    &self.shared,
                    &children::child_id(&self.id, &request.key),
                    crate::texts::parent_stopped_waiting(crate::texts::of_item(&self.shared, &self.id)),
                )?;
            }
            self.shared.resolve(&self.id, &request.key, EffectOutcome::Cancelled)?;
        }
        Ok(())
    }

    fn key_for(&self, item: &WorkItem, ledger: &Ledger, command: &Command) -> IdempotencyKey {
        let step = command.step.clone().unwrap_or_default();
        let attempt = item
            .step(&step, Some(&command.branch))
            .filter(|_| command.step.is_some())
            .map_or(ledger.rewinds, |run| run.attempt);
        IdempotencyKey::new(self.id.as_str(), &step, Some(&command.branch), command.seq, attempt)
    }

    async fn start(
        &mut self,
        basis: u64,
        ledger: &Ledger,
        pending: Vec<Command>,
        unheard: &BTreeSet<u64>,
    ) -> Result<Turned> {
        let item = self.shared.item(&self.id)?;
        let fresh: Vec<Command> =
            pending.into_iter().filter(|command| !self.inflight.contains_key(&command.seq)).collect();
        let mut requests = Vec::new();
        let mut launches = Vec::new();
        for mut command in fresh {
            let key = match ledger.requested.get(&command.seq) {
                Some(known) => {
                    if let Effect::AgentRun { input, .. } = &known.effect {
                        command.args.clone_from(input);
                    }
                    if let Some(refreshed) = refreshed(ledger, known, &command) {
                        requests.push(WorkflowEvent::EffectRequested(refreshed));
                    }
                    known.key.clone()
                }
                None => {
                    let key = self.key_for(&item, ledger, &command);
                    let mut request = EffectRequest::new(key.clone(), command.effect())
                        .with_retry(command.retry(&self.shared.config.limits.retry));
                    request.timeout = command.timeout.map(std::time::Duration::from_millis);
                    requests.push(WorkflowEvent::EffectRequested(request));
                    key
                }
            };
            let resume = (command.kind == AGENT)
                .then(|| ledger.progress.get(&command.seq).and_then(|data| data["session"].as_str().map(str::to_owned)))
                .flatten();
            launches.push(Launch { command, key, resume });
        }
        if !requests.is_empty() && self.shared.append_since(&self.id, basis, &requests)?.is_none() {
            return Ok(Turned::Again);
        }
        let mut seat = None;
        if self.permit.is_none() && launches.iter().any(|launched| launched.command.works()) {
            match self.seated().await? {
                Some(taken) => seat = Some(taken),
                None => return Ok(Turned::Queued),
            }
        }
        for launched in launches {
            let works = launched.command.works();
            if works
                && self.permit.is_none()
                && let Some(taken) = seat.take()
            {
                self.unlisted();
                self.permit = self.permitted(taken).await;
                let now = self.shared.item(&self.id)?;
                if now.is_ended() || self.shared.rewound_since(&self.id, &now, basis)? {
                    self.permit = None;
                    return Ok(Turned::Again);
                }
            }
            let (seq, key) = (launched.command.seq, launched.key.clone());
            let tasks = launch(&self.shared, &self.id, launched, unheard)?;
            self.inflight.insert(seq, Inflight { key, tasks, works });
        }
        Ok(Turned::Waits)
    }

    async fn seated(&self) -> Result<Option<Seat>> {
        let goes_on = self.worked.is_some_and(|worked| worked.elapsed() < GOES_ON);
        loop {
            if let Some(seat) = capacity::seat(&self.shared, goes_on) {
                return Ok(Some(seat));
            }
            if self.owned.is_some() {
                capacity::queue(&self.shared, &self.id)?;
                return Ok(None);
            }
            tokio::time::sleep(SEAT_AGAIN).await;
        }
    }

    async fn permitted(&self, seat: Seat) -> Option<Permit> {
        let local = Arc::clone(&self.shared.permits).acquire_owned().await.ok()?;
        Some(Permit { _local: local, _place: ownership::place(&self.shared, &self.id).await, _seat: seat })
    }

    fn close(&mut self, item: &WorkItem) -> Result<()> {
        self.abort_all();
        for child in item.children.iter().filter(|child| !child.finished) {
            crate::api::cancel_item(
                &self.shared,
                &child.id,
                crate::texts::parent_finished(crate::texts::of_item(&self.shared, &item.id)),
            )?;
        }
        crate::release::release(&self.shared, item);
        crate::content_pin::forget(&self.shared, &item.id);
        self.shared.emit(OrchestratorEvent::ItemEnded { item: item.id.clone() });
        if let Some(parent) = &item.parent {
            self.shared.wake(parent, Wake::Poke);
        }
        Ok(())
    }
}

fn run_script(script: &Script, activation: &mut Value) -> Result<Activated> {
    activation["target"] = script.target.clone();
    let value = script.activate(activation).map_err(Error::Script)?;
    serde_json::from_value(value).map_err(|error| Error::Script(error.to_string()))
}

fn refreshed(ledger: &Ledger, known: &EffectRequest, command: &Command) -> Option<EffectRequest> {
    let open = !ledger.resolved.contains_key(&command.seq);
    let effect = command.effect();
    let changed =
        open && kind_of(&known.effect) == WAIT_HUMAN && kind_of(&effect) == WAIT_HUMAN && known.effect != effect;
    changed.then(|| EffectRequest { effect, ..known.clone() })
}
