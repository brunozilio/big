use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use connectors::ExternalEvent;
use domain::breaker::{Breaker, Trip};
use domain::effect::{EffectOutcome, ErrorClass, IdempotencyKey};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use platform::CancellationToken;
use serde_json::Value;
use store::{Appending, LinkOf, Notice, Store};
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::AbortHandle;

use crate::activation::Script;
use crate::anchored::Anchored;
use crate::asks::Asks;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::events::{OrchestratorEvent, Wake};
use crate::lease::Leases;
use crate::matching::event_matches;
use crate::repos::{self, Checkout};
use crate::resources::Resources;

const TRIES: u32 = 40;
const AGAIN: Duration = Duration::from_millis(4);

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
    pub hurried: Mutex<BTreeSet<String>>,
    pub permits: Arc<Semaphore>,
    pub token: CancellationToken,
    pub sync: OnceLock<Arc<sync::Synchronizer>>,
    pub leases: Leases,
    runners: Mutex<HashMap<ItemId, (u64, mpsc::UnboundedSender<Wake>)>>,
    generation: AtomicU64,
    scripts: Mutex<HashMap<ScriptKey, Arc<Script>>>,
    pub(crate) pinned: Mutex<HashMap<ItemId, Arc<Script>>>,
    pub(crate) started_code: crate::content_pin::StartedCode,
    shadowed: Mutex<HashSet<(String, PathBuf)>>,
    appending: Mutex<()>,
    pub notices: crate::notices::Notices,
    pub ownership: crate::ownership::Ownership,
    pub places: crate::places::Places,
    pub capacity: crate::capacity::Capacity,
    pub breakers: Arc<Mutex<Breaker>>,
}

const BREAKER_HOUR: u64 = 3_600_000;
const BREAKER_MINUTE: u64 = 60_000;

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
            hurried: Mutex::default(),
            token: CancellationToken::new(),
            sync: OnceLock::new(),
            leases: Leases::default(),
            runners: Mutex::default(),
            generation: AtomicU64::new(0),
            scripts: Mutex::default(),
            pinned: Mutex::default(),
            started_code: crate::content_pin::StartedCode::default(),
            shadowed: Mutex::default(),
            appending: Mutex::default(),
            notices: crate::notices::Notices::default(),
            ownership: crate::ownership::Ownership::default(),
            places: crate::places::Places::default(),
            capacity: crate::capacity::Capacity::default(),
            breakers: Arc::new(Mutex::new(Breaker::default())),
        }
    }

    pub fn breaker_allow(&self, key: &str) -> bool {
        self.breakers.lock().unwrap_or_else(PoisonError::into_inner).allow(key, now_ms().max(0) as u64)
    }

    pub fn breaker_trip(&self, key: &str, class: ErrorClass) {
        let now = now_ms().max(0) as u64;
        let (trip, cool) = match class {
            ErrorClass::Permanent => (Trip::Permanent, BREAKER_HOUR),
            ErrorClass::Auth => (Trip::Permanent, BREAKER_HOUR),
            _ => (Trip::Transient, 5 * BREAKER_MINUTE),
        };
        let opened = self.breakers.lock().unwrap_or_else(PoisonError::into_inner).fail(key, now, trip, cool);
        if opened {
            tracing::warn!(circuit = key, ?trip, "the circuit opened after repeated failure");
        }
    }

    pub fn breaker_clear(&self, key: &str) {
        self.breakers.lock().unwrap_or_else(PoisonError::into_inner).success(key);
    }

    pub fn emit(&self, event: OrchestratorEvent) {
        let _ = self.events.send(event);
    }

    pub fn append(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<WorkItem> {
        if matches!(events.first(), Some(WorkflowEvent::ItemCreated { .. })) {
            self.create(item, events)?;
            return self.item(item);
        }
        let kept = self.changed(item, |_| Ok(Some(events.to_vec())))?;
        kept.map_or_else(|| self.item(item), Ok)
    }

    pub fn create(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<bool> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        let notices = crate::notices::of(&self.config, item, 0, events);
        let made = self.store.create(item, &Appending { events, notices: &notices, link: None });
        let Some(state) = self.kept(made)? else { return Ok(false) };
        self.begin_code(&state);
        self.appended(item, events, &notices, &state)?;
        Ok(true)
    }

    pub fn end_with(
        &self,
        item: &ItemId,
        mut ending: impl FnMut(&WorkItem) -> Vec<WorkflowEvent>,
    ) -> Result<Option<WorkItem>> {
        self.changed(item, |state| Ok((!state.is_ended()).then(|| ending(state))))
    }

    pub fn append_open(&self, item: &ItemId, events: &[WorkflowEvent], then: impl FnOnce()) -> Result<bool> {
        let kept = self.append_if(item, |_| Some(events.to_vec()))?;
        if kept {
            then();
        }
        Ok(kept)
    }

    pub fn append_if(
        &self,
        item: &ItemId,
        mut build: impl FnMut(&WorkItem) -> Option<Vec<WorkflowEvent>>,
    ) -> Result<bool> {
        let kept = self.changed(item, |state| Ok(if state.is_ended() { None } else { build(state) }))?;
        Ok(kept.is_some())
    }

    pub fn append_since(&self, item: &ItemId, basis: u64, events: &[WorkflowEvent]) -> Result<Option<WorkItem>> {
        self.changed(item, |state| {
            let stands = !state.is_ended() && !self.rewound_since(item, state, basis)?;
            Ok(stands.then(|| events.to_vec()))
        })
    }

    pub fn rewound_since(&self, item: &ItemId, state: &WorkItem, basis: u64) -> Result<bool> {
        if state.version == basis {
            return Ok(false);
        }
        let later = self.store.events(item, basis)?;
        Ok(later.iter().any(|(_, event)| matches!(event, WorkflowEvent::Rewound { .. })))
    }

    pub fn changed(
        &self,
        item: &ItemId,
        build: impl FnMut(&WorkItem) -> Result<Option<Vec<WorkflowEvent>>>,
    ) -> Result<Option<WorkItem>> {
        self.changed_with(item, None, build)
    }

    pub fn link(&self, item: &ItemId, workflow: &str, member: &ItemId) -> Result<bool> {
        let link = LinkOf { workflow, member };
        let linked =
            |state: &WorkItem| (!state.is_ended()).then(|| vec![WorkflowEvent::Linked { item: member.clone() }]);
        Ok(self.changed_with(item, Some(link), |state| Ok(linked(state)))?.is_some())
    }

    fn changed_with(
        &self,
        item: &ItemId,
        link: Option<LinkOf<'_>>,
        mut build: impl FnMut(&WorkItem) -> Result<Option<Vec<WorkflowEvent>>>,
    ) -> Result<Option<WorkItem>> {
        for tried in 0..TRIES {
            if tried > 0 {
                std::thread::sleep(
                    AGAIN * tried.min(10) + Duration::from_millis(u64::from(uuid::Uuid::new_v4().as_bytes()[0] % 8)),
                );
            }
            let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
            let state = self.item(item)?;
            let Some(events) = build(&state)? else { return Ok(None) };
            if let Some(kept) = self.written(item, state.version, &events, link)? {
                return Ok(Some(kept));
            }
        }
        Err(Error::Contended(item.to_string()))
    }

    fn written(
        &self,
        item: &ItemId,
        version: u64,
        events: &[WorkflowEvent],
        link: Option<LinkOf<'_>>,
    ) -> Result<Option<WorkItem>> {
        let notices = crate::notices::of(&self.config, item, version, events);
        let kept = self.store.append_with(item, version, &Appending { events, notices: &notices, link });
        let Some(state) = self.kept(kept)? else { return Ok(None) };
        self.appended(item, events, &notices, &state)?;
        Ok(Some(state))
    }

    fn kept<T>(&self, outcome: store::Result<T>) -> Result<T> {
        outcome.map_err(|error| {
            if error.lost() {
                self.ownership.lost(store::fence::current().as_deref());
            }
            Error::from(error)
        })
    }

    pub fn append_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool> {
        let _guard = self.appending.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(self.written(item, version, events, None)?.is_some())
    }

    fn appended(&self, item: &ItemId, events: &[WorkflowEvent], notices: &[Notice], state: &WorkItem) -> Result<()> {
        if self.config.servers.is_some() {
            let written = u64::try_from(events.len()).unwrap_or(0);
            self.ownership.wrote(item, state.version.saturating_sub(written), state.version);
        }
        self.shelve(item, events)?;
        if !events.is_empty() {
            self.emit(OrchestratorEvent::ItemChanged { item: item.clone(), version: state.version });
        }
        self.notices.told(notices, self.config.focused);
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
        let resolved = self.append_if(item, |state| resolution(state, key, outcome.clone()))?;
        if resolved {
            self.wake(item, Wake::Poke);
        }
        Ok(resolved)
    }

    pub fn wake(&self, item: &ItemId, wake: Wake) -> bool {
        let runners = self.runners.lock().unwrap_or_else(PoisonError::into_inner);
        runners.get(item).is_some_and(|(_, sender)| sender.send(wake).is_ok())
    }

    pub fn running(&self, item: &ItemId) -> bool {
        let runners = self.runners.lock().unwrap_or_else(PoisonError::into_inner);
        runners.get(item).is_some_and(|(_, sender)| !sender.is_closed())
    }

    pub fn idle(&self) -> bool {
        self.runners.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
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
        let (token, lost) = (self.token.clone(), self.ownership.losing());
        let fence = store::fence::current();
        tokio::spawn(store::fence::within(fence, async move {
            tokio::select! {
                () = token.cancelled() => {}
                () = lost.cancelled() => {}
                () = work => {}
            }
        }))
        .abort_handle()
    }

    pub fn checkouts(&self, item: &WorkItem) -> Vec<Checkout> {
        let live = crate::application::live(&self.store, &item.input);
        let found = repos::of_input(&live);
        crate::places::repository::located(self, &item.input, found)
    }

    pub fn consulted(&self, item: &WorkItem) -> Vec<(Value, Checkout)> {
        let group = crate::application::group_of(&item.input);
        let Some(group) = group.filter(|_| crate::application::id_of(&item.input).is_none()) else {
            return self.checkouts(item).into_iter().map(|checkout| (item.input.clone(), checkout)).collect();
        };
        let held = crate::application::of_group(&self.store, &group);
        let found = held.into_iter().flat_map(|application| {
            let mut input = item.input.clone();
            input["application"] = serde_json::json!(application);
            let listed = repos::of_input(&input).into_iter().filter(|found| !found.id.is_empty()).collect();
            let listed = crate::places::repository::located(self, &input, listed);
            listed.into_iter().map(move |checkout| (input.clone(), checkout))
        });
        found.collect()
    }

    pub fn home(&self, input: &Value) -> Option<PathBuf> {
        let found = repos::of_input(&crate::application::live(&self.store, input));
        crate::places::repository::located(self, input, found).into_iter().next().and_then(|first| first.directory)
    }

    pub fn homes(&self, input: &Value) -> Vec<PathBuf> {
        let live = crate::application::whole(&self.store, input);
        let listed = crate::places::repository::located(self, input, repos::of_input(&live));
        let mut found: Vec<PathBuf> = Vec::new();
        for directory in listed.into_iter().filter_map(|checkout| checkout.directory) {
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
        pinned.map_or_else(|| self.script_started(item), Ok)
    }

    pub fn refresh_scripts(&self) -> Result<()> {
        let mut pinned = HashMap::new();
        let alone = content::generation::pins().is_none();
        for item in self.store.active_items()?.into_iter().filter(|_| alone) {
            if let Ok(script) = self.script_for(&item) {
                pinned.insert(item.id, script);
            }
        }
        *self.pinned.lock().unwrap_or_else(PoisonError::into_inner) = pinned;
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.started_code.clear();
        Ok(())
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
        crate::triggers::checked(&self.config.connectors, self.config.platform, &loaded.described, workflow)
            .map_err(Error::Script)?;
        let loaded = Arc::new(loaded);
        let mut scripts = self.scripts.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(scripts.entry(key).or_insert(loaded)))
    }

    pub fn forget_scripts(&self) {
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner).clear();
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
