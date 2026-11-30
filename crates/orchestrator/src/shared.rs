use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use connectors::ExternalEvent;
use domain::effect::{EffectOutcome, IdempotencyKey};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use platform::CancellationToken;
use serde_json::Value;
use store::Store;
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::AbortHandle;

use crate::activation::Script;
use crate::anchored::Anchored;
use crate::asks::Asks;
use crate::lease::Leases;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::events::{OrchestratorEvent, Wake};
use crate::matching::event_matches;
use crate::repos::{self, Checkout};
use crate::resources::Resources;

type ScriptKey = (Vec<PathBuf>, String);

#[derive(Debug, Clone, PartialEq)]
pub struct EventWait {
    pub item: ItemId,
    pub key: IdempotencyKey,
    pub kind: String,
    pub filter: Value,
    pub anchors: Vec<Anchored>,
    pub taken: BTreeSet<String>,
}

impl EventWait {
    pub fn takes(&self, event: &ExternalEvent, value: &Value) -> bool {
        event.answers(&self.kind)
            && event_matches(&self.filter, value)
            && !self.taken.contains(&event.id)
            && !crate::anchored::outdated(&self.anchors, value)
    }
}

#[derive(Debug)]
pub struct Shared {
    pub config: Config,
    pub store: Arc<Store>,
    pub events: broadcast::Sender<OrchestratorEvent>,
    pub asks: Asks,
    pub steering: crate::steering::Steering,
    pub waits: Mutex<Vec<EventWait>>,
    pub permits: Arc<Semaphore>,
    pub token: CancellationToken,
    pub sync: OnceLock<Arc<sync::Synchronizer>>,
    pub leases: Leases,
    runners: Mutex<HashMap<ItemId, (u64, mpsc::UnboundedSender<Wake>)>>,
    generation: AtomicU64,
    scripts: Mutex<HashMap<ScriptKey, Arc<Script>>>,
    pinned: Mutex<HashMap<ItemId, Arc<Script>>>,
    shadowed: Mutex<HashSet<(String, PathBuf)>>,
    appending: Mutex<()>,
    pub observed: Mutex<Vec<ItemId>>,
    pub observing: tokio::sync::Notify,
    pub progress: Mutex<Vec<crate::progress::Progress>>,
    pub progressing: tokio::sync::Notify,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

pub fn timeout_timer(key: &IdempotencyKey) -> String {
    format!("timeout:{key}")
}

pub fn resolution(state: &WorkItem, key: &IdempotencyKey, outcome: EffectOutcome) -> Option<Vec<WorkflowEvent>> {
    let open = state.effects.get(&key.to_string()).is_some_and(|entry| entry.outcome.is_none());
    if !open {
        return None;
    }
    let mut events = vec![WorkflowEvent::EffectResolved { key: key.clone(), outcome }];
    for timer in [key.to_string(), timeout_timer(key)] {
        if state.timers.contains_key(&timer) {
            events.push(WorkflowEvent::TimerFired { id: timer });
        }
    }
    Some(events)
}

impl Shared {
    pub fn new(config: Config) -> Shared {
        let (events, _) = broadcast::channel(1024);
        Shared {
            store: Arc::clone(&config.store),
            permits: Arc::new(Semaphore::new(config.limits.max_parallel_items)),
            config,
            events,
            asks: Asks::default(),
            steering: crate::steering::Steering::default(),
            waits: Mutex::default(),
            token: CancellationToken::new(),
            sync: OnceLock::new(),
            leases: Leases::default(),
            runners: Mutex::default(),
            generation: AtomicU64::new(0),
            scripts: Mutex::default(),
            pinned: Mutex::default(),
            shadowed: Mutex::default(),
            appending: Mutex::default(),
            observed: Mutex::default(),
            observing: tokio::sync::Notify::new(),
            progress: Mutex::default(),
            progressing: tokio::sync::Notify::new(),
        }
    }

    pub fn emit(&self, event: OrchestratorEvent) {
        let _ = self.events.send(event);
    }

    pub fn append(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<WorkItem> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        self.append_locked(item, events)
    }

    pub fn end_with(
        &self,
        item: &ItemId,
        ending: impl FnOnce(&WorkItem) -> Vec<WorkflowEvent>,
    ) -> Result<Option<WorkItem>> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        let state = self.item(item)?;
        if state.is_ended() {
            return Ok(None);
        }
        let events = ending(&state);
        self.append_locked(item, &events).map(Some)
    }

    pub fn append_open(&self, item: &ItemId, events: &[WorkflowEvent], then: impl FnOnce()) -> Result<bool> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        if self.item(item)?.is_ended() {
            return Ok(false);
        }
        self.append_locked(item, events)?;
        then();
        Ok(true)
    }

    fn append_locked(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<WorkItem> {
        let state = self.store.append(item, events)?;
        self.appended(item, events, &state)?;
        Ok(state)
    }

    pub fn append_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = self.store.append_at(item, version, events)? else { return Ok(false) };
        self.appended(item, events, &state)?;
        Ok(true)
    }

    fn appended(&self, item: &ItemId, events: &[WorkflowEvent], state: &WorkItem) -> Result<()> {
        self.shelve(item, events)?;
        if !events.is_empty() {
            self.emit(OrchestratorEvent::ItemChanged { item: item.clone(), version: state.version });
        }
        if self.config.factory.enabled && crate::factory::relevant(events) {
            let mut observed = self.observed.lock().unwrap_or_else(PoisonError::into_inner);
            if !observed.contains(item) {
                observed.push(item.clone());
            }
            self.observing.notify_one();
        }
        let told = crate::progress::told(self.config.platform, item, state.version, events);
        if !told.is_empty() {
            self.progress.lock().unwrap_or_else(PoisonError::into_inner).extend(told);
            self.progressing.notify_one();
        }
        Ok(())
    }

    fn shelve(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<()> {
        for event in events {
            match event {
                WorkflowEvent::Cancelled { .. } => self.store.archive_item(item.as_str(), now_ms())?,
                WorkflowEvent::Rewound { .. } => self.store.unarchive_item(item.as_str())?,
                _ => {}
            }
        }
        Ok(())
    }

    pub fn item(&self, item: &ItemId) -> Result<WorkItem> {
        self.store.item(item)?.ok_or_else(|| Error::UnknownItem(item.to_string()))
    }

    pub fn resolve(&self, item: &ItemId, key: &IdempotencyKey, outcome: EffectOutcome) -> Result<bool> {
        let resolved = self.append_if(item, |state| resolution(state, key, outcome))?;
        if resolved {
            self.wake(item, Wake::Poke);
        }
        Ok(resolved)
    }

    pub fn append_if(&self, item: &ItemId, build: impl FnOnce(&WorkItem) -> Option<Vec<WorkflowEvent>>) -> Result<bool> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        let state = self.item(item)?;
        if state.is_ended() {
            return Ok(false);
        }
        let Some(events) = build(&state) else { return Ok(false) };
        self.append_locked(item, &events)?;
        Ok(true)
    }

    pub fn wake(&self, item: &ItemId, wake: Wake) -> bool {
        let runners = self.runners.lock().unwrap_or_else(PoisonError::into_inner);
        runners.get(item).is_some_and(|(_, sender)| sender.send(wake).is_ok())
    }

    pub fn register(&self, item: &ItemId) -> Option<(u64, mpsc::UnboundedReceiver<Wake>)> {
        let mut runners = self.runners.lock().unwrap_or_else(PoisonError::into_inner);
        if runners.get(item).is_some_and(|(_, sender)| !sender.is_closed()) {
            return None;
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        runners.insert(item.clone(), (generation, sender));
        Some((generation, receiver))
    }

    pub fn unregister(&self, item: &ItemId, generation: u64) {
        let mut runners = self.runners.lock().unwrap_or_else(PoisonError::into_inner);
        if runners.get(item).is_some_and(|(known, _)| *known == generation) {
            runners.remove(item);
        }
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        let token = self.token.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = token.cancelled() => {}
                () = work => {}
            }
        })
        .abort_handle()
    }

    pub fn checkouts(&self, item: &WorkItem) -> Vec<Checkout> {
        repos::of_input(&crate::application::live(&self.store, &item.input), self.config.repo.as_deref())
    }

    pub fn home(&self, input: &Value) -> Option<PathBuf> {
        repos::home(&crate::application::live(&self.store, input), self.config.repo.as_deref())
    }

    pub fn homes(&self, input: &Value) -> Vec<PathBuf> {
        let live = crate::application::whole(&self.store, input);
        let mut found: Vec<PathBuf> = Vec::new();
        for directory in repos::of_input(&live, None).into_iter().filter_map(|checkout| checkout.directory) {
            if !found.contains(&directory) {
                found.push(directory);
            }
        }
        if found.iter().all(|directory| self.config.repo.as_deref() == Some(directory.as_path())) {
            return Vec::new();
        }
        found
    }

    pub fn resources_for(&self, input: &Value) -> Resources {
        self.resources_in(&self.homes(input))
    }

    pub fn resources_in(&self, homes: &[PathBuf]) -> Resources {
        if homes.is_empty() {
            return self.config.resources.clone();
        }
        self.warn_shadowed(homes);
        self.config.resources.in_repos(homes)
    }

    fn warn_shadowed(&self, homes: &[PathBuf]) {
        let mut warned = self.shadowed.lock().unwrap_or_else(PoisonError::into_inner);
        for found in crate::resources::shadowed(homes) {
            if warned.insert((found.workflow.clone(), found.hidden.clone())) {
                tracing::warn!(
                    workflow = found.workflow,
                    kept = %found.kept.display(),
                    hidden = %found.hidden.display(),
                    "two repositories of the application define the same workflow; the first repository's one is used"
                );
            }
        }
    }

    pub fn script(&self, workflow: &str) -> Result<Arc<Script>> {
        self.script_in(&[], workflow)
    }

    pub fn script_for(&self, item: &WorkItem) -> Result<Arc<Script>> {
        let pinned = self.pinned.lock().unwrap_or_else(PoisonError::into_inner).get(&item.id).cloned();
        pinned.map_or_else(|| self.script_within(&item.input, &item.workflow), Ok)
    }

    pub fn refresh_scripts(&self) -> Result<()> {
        let mut pinned = HashMap::new();
        for item in self.store.active_items()? {
            if let Ok(script) = self.script_for(&item) {
                pinned.insert(item.id, script);
            }
        }
        *self.pinned.lock().unwrap_or_else(PoisonError::into_inner) = pinned;
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner).clear();
        Ok(())
    }

    pub fn unpin(&self, id: &ItemId) {
        self.pinned.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
    }

    pub fn script_within(&self, input: &Value, workflow: &str) -> Result<Arc<Script>> {
        self.script_in(&self.homes(input), workflow)
    }

    pub fn script_in(&self, homes: &[PathBuf], workflow: &str) -> Result<Arc<Script>> {
        let key = (homes.to_vec(), workflow.to_owned());
        if let Some(found) = self.scripts.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Ok(Arc::clone(found));
        }
        let resources = self.resources_in(homes);
        let loaded = Script::load(&resources, workflow).map_err(Error::Script)?;
        crate::triggers::checked(&self.config.connectors, self.config.platform, &loaded.described, workflow).map_err(Error::Script)?;
        let loaded = Arc::new(loaded);
        let mut scripts = self.scripts.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(scripts.entry(key).or_insert(loaded)))
    }

    pub fn forget_script(&self, workflow: &str) {
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner).retain(|(_, name), _| name != workflow);
    }

    pub fn hurry(&self) {
        if let Some(sync) = self.sync.get() {
            sync.hurry();
        }
    }

    pub fn forget_waits(&self, item: &ItemId, key: Option<&IdempotencyKey>) {
        let mut waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
        waits.retain(|wait| &wait.item != item || key.is_some_and(|key| &wait.key != key));
    }
}
