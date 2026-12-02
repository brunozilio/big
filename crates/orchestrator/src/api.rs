use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use domain::workflow::{ItemId, StepState, WorkItem, WorkflowEvent};
use domain::{AskId, Decision};
use serde_json::{Value, json};
use sync::{Health, StoreView, Synchronizer};
use tokio::sync::broadcast;

use crate::asks::PendingAsk;
use crate::cards::AgentCard;
use crate::config::Config;
use crate::defaults::{self, Candidate};
use crate::error::{Error, Result};
use crate::events::{OrchestratorEvent, Wake};
use crate::ledger::Ledger;
use crate::rewind;
use crate::runner::ensure;
use crate::shared::Shared;
use crate::sink::KernelSink;
use crate::triggers::Fired;
use crate::views::{ItemSummary, StepView, attempts, ends, live_blocks, summary, view_state};

const STOPPING: Duration = Duration::from_secs(12);
const STOPPING_POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub struct Orchestrator {
    pub(crate) shared: Arc<Shared>,
}

#[derive(Debug)]
pub struct Handle {
    orchestrator: Orchestrator,
}

impl Deref for Handle {
    type Target = Orchestrator;

    fn deref(&self) -> &Orchestrator {
        &self.orchestrator
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.orchestrator.shutdown();
    }
}

#[derive(Debug)]
pub(crate) struct Made {
    pub id: ItemId,
    pub parent: Option<ItemId>,
    pub accepting: bool,
}

impl Made {
    pub fn known(id: ItemId) -> Made {
        Made { id, parent: None, accepting: false }
    }
}

pub fn cancel_item(shared: &Arc<Shared>, id: &ItemId, reason: &str) -> Result<()> {
    let cancelled = |_: &WorkItem| vec![WorkflowEvent::Cancelled { reason: reason.to_owned() }];
    let Some(ended) = shared.end_with(id, cancelled)? else { return Ok(()) };
    settle_ended(shared, &ended, reason, cancel_item)
}

pub(crate) fn settle_ended(
    shared: &Arc<Shared>,
    ended: &WorkItem,
    reason: &str,
    child: fn(&Arc<Shared>, &ItemId, &str) -> Result<()>,
) -> Result<()> {
    let id = &ended.id;
    if !shared.wake(id, Wake::Poke) {
        for found in ended.children.iter().filter(|found| !found.finished) {
            child(shared, &found.id, reason)?;
        }
        if let Some(parent) = &ended.parent {
            shared.wake(parent, Wake::Poke);
        }
        crate::release::release(shared, ended);
        crate::asks::refresh(shared, ended);
        shared.emit(OrchestratorEvent::ItemEnded { item: id.clone() });
    }
    Ok(())
}

impl Orchestrator {
    pub fn start(config: Config) -> Result<Handle> {
        let (syncing, focused) = (config.sync, config.focused);
        let shared = Arc::new(Shared::new(config));
        if let Some(mail) = &shared.config.mail {
            mail.attach(&shared);
        }
        if syncing {
            start_sync(&shared);
        }
        crate::ownership::watch(&shared)?;
        crate::notices::watch(&shared);
        crate::places::watch(&shared);
        if !focused {
            crate::asks::restore(&shared)?;
            crate::schedules::watch(&shared);
            crate::deadlines::watch(&shared);
            if shared.config.servers.is_none() {
                for item in shared.store.active_items()? {
                    ensure(&shared, &item.id);
                }
            }
        }
        Ok(Handle { orchestrator: Orchestrator { shared } })
    }

    pub fn shutdown(&self) {
        self.shared.token.cancel();
        if let Some(sync) = self.shared.sync.get() {
            sync.stop();
        }
    }

    pub async fn stopped(&self) {
        self.shutdown();
        let leaving = Arc::clone(&self.shared);
        let _ = tokio::task::spawn_blocking(move || crate::capacity::withdraw(&leaving)).await;
        let deadline = tokio::time::Instant::now() + STOPPING.max(self.shared.config.places.drain);
        while !self.shared.idle() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(STOPPING_POLL).await;
        }
        crate::places::all_saved(&self.shared, deadline).await;
    }

    pub fn refresh(&self) -> Result<()> {
        self.shared.refresh_scripts()
    }

    pub fn clear_circuits_for_connection(&self, connection: &str) {
        self.shared.breaker_clear(&format!("poll:{connection}"));
    }

    pub fn watch(&self, watch: crate::config::Watch) {
        let _ = self.shared.config.watch.set(watch);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OrchestratorEvent> {
        self.shared.events.subscribe()
    }

    pub fn health(&self) -> Option<Arc<Health>> {
        self.shared.sync.get().map(|sync| Arc::clone(sync.health()))
    }

    pub fn directory(&self) -> Option<PathBuf> {
        self.shared.config.repo.clone()
    }

    pub async fn lease_callback(&self, token: &str) -> Result<crate::LeaseAnswer> {
        crate::lease::callback(&self.shared, token).await
    }

    pub fn workflows(&self) -> Vec<String> {
        self.shared.config.resources.workflows()
    }

    pub fn create_item(&self, workflow: &str, input: Value) -> Result<ItemId> {
        self.create_with(workflow, input, None)
    }

    pub(crate) fn create_with(&self, workflow: &str, input: Value, parent: Option<ItemId>) -> Result<ItemId> {
        let id = ItemId::new();
        self.create_as(workflow, input, Made { id: id.clone(), parent, accepting: false })?;
        Ok(id)
    }

    pub(crate) fn create_as(&self, workflow: &str, mut input: Value, made: Made) -> Result<bool> {
        let Made { id, parent, accepting } = made;
        if self.shared.store.version_of(&id)?.is_some() {
            return Ok(false);
        }
        let resources = self.shared.resources_for(&input);
        if resources.workflow(workflow).is_none() {
            return Err(Error::Script(format!("there is no workflow named {workflow}")));
        }
        if parent.is_none() {
            crate::factory::stamp(&self.shared, &resources, &mut input)?;
            self.stamp_owner(workflow, &mut input)?;
        }
        self.stamp_language(&mut input, parent.as_ref())?;
        if parent.is_none() {
            match self.shared.script_within(&input, workflow) {
                Ok(script) => crate::branches::stamp(&script, id.as_str(), &mut input),
                Err(error) if !(content::sdk_installed() && content::content_installed()) => return Err(error),
                Err(error) => tracing::warn!(%error, "the workflow's branch rule could not be read"),
            }
        }
        let named = parent.is_none() && !crate::naming::titled(&input);
        let text = input["text"].as_str().or(input["title"].as_str()).unwrap_or_default().to_owned();
        let wanted = input["model"].as_str().map(str::to_owned);
        let shared_home = |home: &PathBuf| self.shared.config.servers.is_none() || home.is_dir();
        let home = self.shared.home(&input).filter(shared_home).unwrap_or_else(|| self.shared.config.data.clone());
        let created = WorkflowEvent::ItemCreated { id: id.clone(), workflow: workflow.to_owned(), parent, input };
        let opened = accepting.then_some(WorkflowEvent::Accepting { on: true });
        let events: Vec<WorkflowEvent> = std::iter::once(created).chain(opened).collect();
        if !self.shared.create(&id, &events)? {
            return Ok(false);
        }
        crate::capacity::begun(&self.shared, &id)?;
        if named && !text.trim().is_empty() {
            crate::naming::name(&self.shared, id.clone(), text, home, wanted);
        }
        Ok(true)
    }

    fn stamp_owner(&self, workflow: &str, input: &mut Value) -> Result<()> {
        let Some(fields) = input.as_object_mut() else { return Ok(()) };
        if fields.get(domain::principal::OWNER_FIELD).and_then(Value::as_str).is_some() {
            return Ok(());
        }
        let creator = fields.get("creator").and_then(Value::as_str).unwrap_or(domain::principal::LOCAL_USER).to_owned();
        let owner = crate::owners::workflow_identity(&self.shared.store, workflow, &creator)?;
        fields.insert(domain::principal::OWNER_FIELD.to_owned(), Value::String(owner));
        Ok(())
    }

    fn stamp_language(&self, input: &mut Value, parent: Option<&ItemId>) -> Result<()> {
        let Some(fields) = input.as_object_mut() else { return Ok(()) };
        if fields.get("language").and_then(Value::as_str).is_some() {
            return Ok(());
        }
        let inherited = match parent {
            Some(parent) => self.shared.store.item(parent)?.map(|item| item.input["language"].clone()),
            None => None,
        };
        let language = match inherited.filter(Value::is_string) {
            Some(language) => language,
            None => json!(self.shared.store.language()?.code()),
        };
        fields.insert("language".to_owned(), language);
        Ok(())
    }

    pub fn item(&self, id: &ItemId) -> Result<Option<WorkItem>> {
        Ok(self.shared.store.item(id)?)
    }

    pub fn items(&self) -> Result<Vec<ItemSummary>> {
        let items = self.shared.store.items()?;
        items.iter().map(|item| self.summarize(item)).collect()
    }

    pub fn summary(&self, id: &ItemId) -> Result<Option<ItemSummary>> {
        self.shared.store.item(id)?.map(|item| self.summarize(&item)).transpose()
    }

    fn summarize(&self, item: &WorkItem) -> Result<ItemSummary> {
        let ledger = Ledger::load(&self.shared.store, &item.id)?;
        let times: Vec<(i64, bool)> =
            self.shared.store.timed_events(&item.id, 0)?.iter().map(|(_, at, event)| (*at, ends(event))).collect();
        let declared = self.declared(item);
        let mut found = summary(item, &ledger, &times, self.shared.asks.count(&item.id), &declared);
        found.plans = self.shared.asks.plans(&item.id);
        for step in found.steps.iter_mut().filter(|step| step.state == StepState::Running) {
            if self.shared.asks.asking(&item.id, &step.id) {
                step.state = StepState::WaitingHuman;
            }
        }
        Ok(found)
    }

    fn declared(&self, item: &WorkItem) -> Vec<(String, Option<String>)> {
        let Ok(script) = self.shared.script_for(item) else { return Vec::new() };
        let chosen = script.target["workflow"].clone();
        let shapes = script.described["workflows"].as_array().cloned().unwrap_or_default();
        let shape = shapes.into_iter().find(|shape| shape["name"] == chosen).unwrap_or(Value::Null);
        let mut found = Vec::new();
        flatten(&shape["steps"], &mut found);
        found
    }

    pub fn output_of(&self, item: &WorkItem) -> Option<domain::workflow::Output> {
        self.shared.script_for(item).ok().and_then(|script| script.output.clone())
    }

    pub async fn step_view(&self, id: &ItemId, step: &str, attempt: Option<u32>) -> Result<StepView> {
        let item = self.shared.item(id)?;
        let ledger = Ledger::load(&self.shared.store, id)?;
        let mut tried = attempts(&ledger, step);
        let held = item.steps.iter().any(|run| run.id == step && run.state == StepState::WaitingHuman);
        if let Some(last) = tried.last_mut().filter(|last| last.state == StepState::Running)
            && (held || self.shared.asks.asking(id, step))
        {
            last.state = StepState::WaitingHuman;
        }
        let latest = tried.last().map_or(0, |last| last.n);
        let chosen = attempt.and_then(|wanted| tried.iter().find(|tried| tried.n == wanted && wanted != latest));
        let kind = ledger.step_type(step);
        let live = if chosen.is_none() {
            live_blocks(&ledger, step, &|action, args| self.shared.config.connectors.call_label(action, args))
        } else {
            None
        };
        let blocks = match (live, kind.clone()) {
            (Some(blocks), _) => blocks,
            (None, Some(kind)) => {
                let request = json!({ "step": kind, "state": view_state(&item, &ledger, step, chosen) });
                let shared = Arc::clone(&self.shared);
                let owner = item.clone();
                tokio::task::spawn_blocking(move || shared.script_for(&owner)?.view(&request).map_err(Error::Script))
                    .await
                    .map_err(|error| Error::Script(error.to_string()))??
            }
            (None, None) => json!([]),
        };
        Ok(StepView {
            item: id.clone(),
            step: step.to_owned(),
            asked: if chosen.is_none() { crate::views::asked(&ledger, step) } else { None },
            kind,
            attempt: chosen.map_or(latest, |chosen| chosen.n),
            attempts: tried.clone(),
            session: crate::views::session_of(&ledger, step, chosen.map(|chosen| chosen.n)),
            blocks,
        })
    }

    pub fn cancel(&self, id: &ItemId) -> Result<()> {
        cancel_item(&self.shared, id, crate::texts::cancelled_by_watcher(crate::texts::of_item(&self.shared, id)))
    }

    pub async fn rerun(&self, id: &ItemId) -> Result<()> {
        let item = self.shared.item(id)?;
        self.shared.forget_script(&item.workflow);
        let (shared, owner) = (Arc::clone(&self.shared), item.clone());
        let _ = tokio::task::spawn_blocking(move || shared.take_new_code(&owner)).await;
        if item.is_ended() {
            let first = item.steps.first().map(|run| run.id.clone()).ok_or_else(|| Error::Ended(id.to_string()))?;
            return self.rewind(id, &first).await;
        }
        self.went_on(&item)?;
        self.shared.append_if(id, |state| {
            state.impediment.is_some().then(|| vec![WorkflowEvent::ImpedimentSet { on: false, reason: None }])
        })?;
        crate::started::again(&self.shared, id)?;
        ensure(&self.shared, id);
        self.shared.wake(id, Wake::Rerun);
        Ok(())
    }

    fn went_on(&self, item: &WorkItem) -> Result<()> {
        let Some(said) = item.impediment.as_ref().and_then(|found| found.reason.as_deref()) else { return Ok(()) };
        for row in self.shared.store.offered_work(said)? {
            self.shared.store.accept_work(&row.place, said)?;
        }
        Ok(())
    }

    pub async fn rewind(&self, id: &ItemId, step: &str) -> Result<()> {
        self.went_on(&self.shared.item(id)?)?;
        rewind::rewind(&self.shared, id, step).await
    }

    pub async fn base_branches(&self, id: &ItemId, repository: &str) -> Result<crate::BaseBranches> {
        crate::bases::branches(&self.shared, id, repository).await
    }

    pub async fn choose_base(&self, id: &ItemId, repository: &str, base: &str, from: Option<&str>) -> Result<()> {
        let choice =
            from.map_or(crate::bases::Choice::Existing, |from| crate::bases::Choice::CreatedFrom(from.to_owned()));
        crate::bases::choose(&self.shared, id, repository, base, choice).await
    }

    pub fn item_sessions(&self, id: &ItemId) -> Result<Vec<crate::ItemSession>> {
        Ok(self.shared.store.item(id)?.map(|item| crate::context::sessions(&item)).unwrap_or_default())
    }

    pub fn context_window(&self, id: &ItemId, model: Option<&str>) -> Result<u64> {
        let item = self.shared.item(id)?;
        Ok(crate::context::window(&self.shared, &item, model))
    }

    pub fn talkers(&self) -> Vec<crate::Talker> {
        crate::cards::talkers(&self.shared.config.resources)
    }

    pub fn talker(&self, name: &str) -> Option<crate::Talker> {
        crate::cards::talker(&self.shared.config.resources, name)
    }

    pub fn session_agents(&self, session: &str) -> Result<Vec<AgentCard>> {
        let items = self.shared.store.items()?;
        let names = crate::cards::agents_of(&items, session);
        Ok(names.iter().map(|name| crate::cards::card(&self.shared.config.resources, name)).collect())
    }

    pub fn agent_by_session(&self) -> Result<std::collections::HashMap<String, String>> {
        Ok(crate::cards::agent_by_session(&self.shared.store.items()?))
    }

    pub fn session_agent(&self, session: &str) -> Result<Option<domain::MainAgentSpec>> {
        let items = self.shared.store.items()?;
        let owner = items.iter().find_map(|item| {
            crate::cards::agents_of(std::slice::from_ref(item), session).into_iter().next().map(|name| (item, name))
        });
        let Some((item, name)) = owner else { return Ok(None) };
        let resources = self.shared.resources_for(&item.input);
        Ok(resources.agent(&name).map(|definition| domain::MainAgentSpec { name, definition: Some(definition.text) }))
    }

    pub fn session_mode(&self, agent: &domain::MainAgentSpec) -> Option<domain::PermissionMode> {
        agent.definition.as_deref().and_then(crate::agent::mode_declared)
    }

    pub async fn around(
        &self,
        item: &domain::workflow::WorkItem,
        folder: &std::path::Path,
    ) -> std::result::Result<crate::agent::Around, String> {
        crate::agent::around(&self.shared, item, folder).await.map_err(crate::agent::Failure::text)
    }

    pub fn asks(&self) -> Vec<PendingAsk> {
        self.shared.asks.list()
    }

    pub fn answer_ask(&self, ask: &AskId, decision: &Decision) -> Result<()> {
        self.answer_ask_with(ask, decision, Value::Null)
    }

    pub fn answer_ask_with(&self, ask: &AskId, decision: &Decision, note: Value) -> Result<()> {
        let unknown = || Error::UnknownAsk(ask.0.clone());
        let (pending, key, live) = self.shared.asks.find(ask).ok_or_else(unknown)?;
        let mut record = json!({
            "ask": pending.ask, "session": pending.session, "decision": decision, "note": note,
            "at": crate::shared::now_ms(), "since": pending.since,
        });
        if self.shared.config.servers.is_some() {
            record["kind"] = serde_json::to_value(&pending.ask.kind).unwrap_or_default();
        }
        if live {
            record[crate::asks::HEARD] = json!(true);
        }
        let data = json!({ "asks": { ask.0.clone(): null }, "answered": { ask.0.clone(): record } });
        let given = WorkflowEvent::EffectProgress { key: key.clone(), data };
        let first = self.shared.append_if(&pending.item, |state| {
            let entry = state.effects.get(&key.to_string()).filter(|entry| entry.outcome.is_none())?;
            entry.progress["answered"][ask.0.as_str()].is_null().then(|| vec![given.clone()])
        })?;
        if first {
            let here = self.shared.config.servers.is_none() || self.shared.running(&pending.item);
            self.shared.asks.answer(ask, decision, here);
        } else {
            self.shared.asks.close(ask);
        }
        self.shared.emit(OrchestratorEvent::AskClosed { item: pending.item.clone(), ask: ask.clone() });
        if first { Ok(()) } else { Err(unknown()) }
    }

    pub fn answered(&self, session: &str) -> Result<Vec<Value>> {
        let items = self.shared.store.items()?;
        let mut found: Vec<Value> = items
            .iter()
            .flat_map(|item| item.effects.values())
            .filter_map(|entry| entry.progress["answered"].as_object())
            .flat_map(|answered| answered.values())
            .filter(|record| record["session"] == session)
            .map(|record| record["note"].clone())
            .filter(|note| !note.is_null())
            .collect();
        found.sort_by(|left, right| left["at"].as_str().cmp(&right["at"].as_str()));
        Ok(found)
    }

    pub(crate) fn shape_within(&self, workflow: &str, within: &Value) -> Option<Value> {
        self.shape_in(&self.shared.homes(within), workflow)
    }

    fn shape_in(&self, homes: &[PathBuf], workflow: &str) -> Option<Value> {
        let script = self.shared.script_in(homes, workflow).ok()?;
        let shapes = script.described["workflows"].as_array().cloned().unwrap_or_default();
        shapes.into_iter().find(|shape| shape["name"] == script.target["workflow"])
    }

    pub fn loads(&self, workflow: &str) -> Result<()> {
        self.shared.script(workflow).map(|_| ())
    }

    pub fn workflows_within(&self, within: &Value) -> Vec<String> {
        self.shared.resources_for(within).workflows()
    }

    pub fn skills_within(&self, within: &Value) -> Vec<String> {
        self.shared.resources_for(within).skills()
    }

    pub fn describe_within(&self, workflow: &str, within: &Value) -> Value {
        let script = self.shared.script_within(within, workflow);
        script.map(|script| script.described.clone()).unwrap_or(Value::Null)
    }

    fn declaring(&self, within: &Value, declares: impl Fn(&Value) -> bool) -> Vec<Candidate> {
        let homes = self.shared.homes(within);
        let resources = self.shared.resources_in(&homes);
        resources
            .workflows()
            .into_iter()
            .map(|name| {
                let declared = self.shape_in(&homes, &name).is_some_and(|shape| declares(&shape));
                let found = resources.workflow(&name);
                let rank = found.map_or(u8::MAX, |found| defaults::rank(found.origin, content::is_linked(&found.path)));
                Candidate { name, declared, rank }
            })
            .collect()
    }

    pub fn default_workflow(&self, within: &Value) -> Option<String> {
        defaults::pick(&self.declaring(within, |shape| shape["default"] == true), brand::workflow::DEFAULT.get())
    }

    pub fn grouping_workflow(&self, within: &Value) -> Option<String> {
        defaults::declared(&self.declaring(within, |shape| defaults::grouping(&shape["groups"]).is_some()))
    }

    pub fn groups(&self, workflow: &str, within: &Value) -> Option<crate::Grouping> {
        self.shape_within(workflow, within).and_then(|shape| defaults::grouping(&shape["groups"]))
    }

    pub fn aside_workflow(&self, within: &Value) -> Option<String> {
        defaults::declared(&self.declaring(within, |shape| shape["aside"] == true))
    }

    pub fn aside(&self, workflow: &str, within: &Value) -> bool {
        self.shape_within(workflow, within).is_some_and(|shape| shape["aside"] == true)
    }

    pub fn accepts(&self, workflow: &str, within: &Value) -> Vec<String> {
        let Some(shape) = self.shape_within(workflow, within) else { return Vec::new() };
        let listed = shape["accepts"].as_array().cloned().unwrap_or_default();
        listed.iter().filter_map(Value::as_str).map(str::to_owned).collect()
    }

    pub(crate) fn triggered(&self, names: &[&str], event: &Value, within: &Value) -> Vec<Fired> {
        let homes = self.shared.homes(within);
        let mut fired = Vec::new();
        for workflow in self.workflows_within(within) {
            let Ok(script) = self.shared.script_in(&homes, &workflow) else { continue };
            if let Some(trigger) = crate::triggers::fired(&script, &workflow, names, event) {
                fired.push(Fired { workflow, trigger });
            }
        }
        fired
    }

    pub fn record_at(&self, id: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool> {
        let written = self.shared.append_at(id, version, events)?;
        if written {
            self.shared.wake(id, Wake::Poke);
        }
        Ok(written)
    }

    pub fn record(&self, id: &ItemId, events: &[WorkflowEvent]) -> Result<()> {
        self.shared.append(id, events)?;
        self.shared.wake(id, Wake::Poke);
        Ok(())
    }
}

fn flatten(steps: &Value, found: &mut Vec<(String, Option<String>)>) {
    for call in steps.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(id) = call["path"].as_str().or_else(|| call["id"].as_str()) else { continue };
        found.push((id.to_owned(), call["step"].as_str().map(str::to_owned)));
        flatten(&call["steps"], found);
    }
}

fn start_sync(shared: &Arc<Shared>) {
    let declared = Arc::new(crate::sink::DeclaredPolicies::new(Arc::downgrade(shared)));
    let view = Arc::new(StoreView::declared_by(Arc::clone(&shared.store), declared));
    let sink = Arc::new(KernelSink::new(Arc::downgrade(shared)));
    let synchronizer = Synchronizer::new(
        Arc::clone(&shared.store),
        Arc::clone(&shared.config.connectors),
        sink,
        view,
        Arc::clone(&shared.breakers),
        shared.config.sync_config.clone(),
    );
    let synchronizer = Arc::new(synchronizer.among(shared.config.servers.clone()));
    if shared.sync.set(Arc::clone(&synchronizer)).is_ok() {
        shared.spawn(async move { synchronizer.run().await });
    }
}

impl Orchestrator {
    pub(crate) fn of(shared: Arc<Shared>) -> Orchestrator {
        Orchestrator { shared }
    }
}
