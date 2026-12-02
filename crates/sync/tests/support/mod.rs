#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use connectors::oauth::Dialect;
use connectors::{
    AccountOption, ActionError, ActionSpec, AuthSpec, Connectors, Credentials, DeviceApp, EventBatch, EventSource,
    ExternalEvent, FakeHttp, FixedClock, Grant, Http, Idempotency, MemoryTokenStore, Provider, ProviderDescriptor,
    TokenKeeper, TokenStore,
};
use domain::breaker::Breaker;
use domain::connection::{Capability, ConnectionId, ProviderKey};
use domain::effect::{Call, Effect, EffectOutcome, EffectRequest, IdempotencyKey};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};
use sync::{Announced, EventSink, ReconcilePolicy, StoreView, SyncConfig, Synchronizer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    BeforeTheWrite,
    DuringTheWrite,
}

#[derive(Debug, Default)]
pub struct World {
    pub batches: VecDeque<Result<Vec<ExternalEvent>, ActionError>>,
    pub cursors: Vec<Option<String>>,
    pub tickets: HashMap<String, (String, bool)>,
    pub jobs: HashMap<String, String>,
    pub batches_of: HashMap<String, String>,
    pub fields: HashMap<String, Value>,
    pub calls: Vec<(String, Value, String)>,
    pub fail: Option<ActionError>,
    pub moving: Option<(Arc<Store>, ItemId, String)>,
    pub overtaking: Option<(Arc<Store>, ItemId, String)>,
    pub during: Option<(Arc<Store>, ItemId, Vec<WorkflowEvent>)>,
    pub refuses: bool,
    pub edited: Option<(When, String)>,
}

#[derive(Debug, Default)]
pub struct Fake {
    world: Mutex<World>,
}

impl Fake {
    pub fn leaked() -> &'static Fake {
        Box::leak(Box::new(Fake::default()))
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn writes(&self) -> Vec<(String, Value, String)> {
        let writes = [MOVE, FLAG];
        self.world().calls.iter().filter(|(action, _, _)| writes.contains(&action.as_str())).cloned().collect()
    }
}

pub const TICKET: &str = "desk.ticket";
pub const MOVE: &str = "desk.move";
pub const FLAG: &str = "desk.flag";
pub const OPEN: &str = "desk.open";
pub const JOB: &str = "line.job";
pub const BATCH: &str = "line.batch";

fn answer(world: &mut World, action: &str, args: &Value) -> Result<Value, ActionError> {
    let text = |name: &str| args[name].as_str().unwrap_or_default().to_owned();
    if let Some((store, item, events)) = world.during.take() {
        store.append(&item, &events).unwrap();
    }
    match action {
        TICKET => {
            if let Some((store, item, to)) = world.moving.take() {
                store.append(&item, &[WorkflowEvent::StatusSet(to.clone())]).unwrap();
                world.tickets.entry(text("id")).or_default().0 = to;
            }
            let (status, flagged) = world.tickets.get(&text("id")).cloned().unwrap_or_default();
            let fields = world.fields.get(&text("id")).cloned().unwrap_or_else(|| json!({}));
            Ok(json!({ "ref": text("id"), "status": status, "flag": { "on": flagged }, "fields": fields }))
        }
        MOVE => {
            if let Some((store, item, to)) = world.overtaking.take() {
                store.append(&item, &[WorkflowEvent::StatusSet(to)]).unwrap();
            }
            let edited = world.edited.take();
            let entry = world.tickets.entry(text("id")).or_default();
            if let Some((When::BeforeTheWrite, to)) = &edited {
                entry.0.clone_from(to);
            }
            if args["expected"].as_str().is_some_and(|expected| expected != entry.0) {
                return Err(ActionError::conflict("it is not what was expected"));
            }
            let changed = entry.0 != text("status");
            entry.0 = text("status");
            let mut answer = json!({ "ref": text("id"), "status": entry.0, "changed": changed });
            if let Some((When::DuringTheWrite, to)) = edited {
                answer["replaced"] = json!({ "to": to, "author": "Ana", "at": "2026-01-01T10:00:00Z" });
            }
            Ok(answer)
        }
        FLAG => {
            if world.refuses {
                return Err(ActionError::conflict("it conflicts"));
            }
            let on = args["on"].as_bool().unwrap_or_default();
            world.tickets.entry(text("id")).or_default().1 = on;
            Ok(json!({ "on": on }))
        }
        OPEN => Ok(json!({ "ref": format!("T-{}", world.tickets.len() + 1) })),
        JOB => {
            let state = world.jobs.get(&text("job")).cloned().unwrap_or_else(|| "open".into());
            Ok(json!({ "ref": text("job"), "state": state }))
        }
        BATCH => {
            let state = world.batches_of.get(&text("batch")).cloned().unwrap_or_else(|| "running".into());
            Ok(json!({ "ref": text("batch"), "state": state, "attempt": 1 }))
        }
        _ => Err(ActionError::permanent(format!("fake does not answer {action}"))),
    }
}

fn actions() -> Vec<ActionSpec> {
    let reads =
        [TICKET, JOB, BATCH].map(|name| ActionSpec::read(name, json!({ "type": "object" }), json!({}), looked()));
    let writes = [MOVE, FLAG, OPEN]
        .map(|name| ActionSpec::write(name, json!({ "type": "object" }), json!({}), Idempotency::Lookup, looked()));
    let mut all: Vec<ActionSpec> = reads.into_iter().chain(writes).collect();
    if let Some(open) = all.iter_mut().find(|spec| spec.name == OPEN) {
        open.reference = json!({ "kind": "ticket", "subject": "/result/ref" });
    }
    if let Some(moves) = all.iter_mut().find(|spec| spec.name == MOVE) {
        let declared =
            json!({ "arg": "expected", "from": { TICKET: "/result/status" }, "replaced": "/result/replaced" });
        moves.condition = serde_json::from_value(declared).ok();
    }
    all
}

fn looked() -> domain::operation::Profile {
    use domain::operation::{Kind, Profile, Reversible, Risk};
    Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, false, false)
}

#[async_trait]
impl Provider for Fake {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            key: ProviderKey::from("fake"),
            name: "Fake".into(),
            logo: "<svg/>".into(),
            capabilities: [DESK, LINE].map(Capability::from).to_vec(),
            auth: AuthSpec::Device(DeviceApp {
                client_id: "c".into(),
                client_secret: None,
                device_endpoint: "https://login.test/device".into(),
                token_endpoint: "https://login.test/token".into(),
                scopes: Vec::new(),
                start_fields: Vec::new(),
                dialect: Dialect::Form,
            }),
            actions: actions(),
        }
    }

    async fn call(
        &self,
        _http: &dyn Http,
        _creds: &Credentials,
        action: &str,
        args: &Value,
        key: &str,
    ) -> Result<Value, ActionError> {
        let mut world = self.world();
        if let Some(error) = world.fail.clone() {
            return Err(error);
        }
        world.calls.push((action.to_owned(), args.clone(), key.to_owned()));
        answer(&mut world, action, args)
    }

    async fn accounts(&self, _http: &dyn Http, _creds: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
        Ok(Vec::new())
    }

    fn events(&self) -> Option<&dyn EventSource> {
        Some(self)
    }
}

#[async_trait]
impl EventSource for Fake {
    async fn poll(
        &self,
        _http: &dyn Http,
        creds: &Credentials,
        cursor: Option<&str>,
        _watch: &[String],
    ) -> Result<EventBatch, ActionError> {
        let mut world = self.world();
        world.cursors.push(cursor.map(str::to_owned));
        if let Some(error) = world.fail.clone() {
            return Err(error);
        }
        let next = cursor.and_then(|text| text.parse::<u64>().ok()).unwrap_or(0) + 1;
        let events = world.batches.pop_front().unwrap_or(Ok(Vec::new()))?;
        let events = events.into_iter().filter(|event| event.connection == creds.connection).collect();
        Ok(EventBatch { events, cursor: next.to_string() })
    }
}

#[derive(Debug)]
pub struct FakeSink {
    store: Arc<Store>,
    pub waiting: Mutex<Vec<String>>,
    pub triggers: Mutex<Vec<String>>,
    pub delivered: Mutex<Vec<ExternalEvent>>,
    pub triggered: Mutex<Vec<ExternalEvent>>,
    pub recorded: Mutex<Vec<(ItemId, WorkflowEvent)>>,
    pub refuse: Mutex<Option<String>>,
    pub between: Mutex<VecDeque<(ItemId, Vec<WorkflowEvent>)>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeSink {
    pub fn new(store: Arc<Store>) -> FakeSink {
        FakeSink {
            store,
            waiting: Mutex::default(),
            triggers: Mutex::default(),
            delivered: Mutex::default(),
            triggered: Mutex::default(),
            recorded: Mutex::default(),
            refuse: Mutex::default(),
            between: Mutex::default(),
        }
    }

    pub fn writes_between(&self, item: &str, events: &[WorkflowEvent]) {
        held(&self.between).push_back((ItemId::from(item), events.to_vec()));
    }

    pub fn wait_on(&self, subject: &str) {
        held(&self.waiting).push(subject.to_owned());
    }

    pub fn trigger_on(&self, kind: &str) {
        held(&self.triggers).push(kind.to_owned());
    }

    pub fn delivered(&self) -> Vec<ExternalEvent> {
        held(&self.delivered).clone()
    }

    pub fn triggered(&self) -> Vec<ExternalEvent> {
        held(&self.triggered).clone()
    }

    pub fn recorded(&self) -> Vec<(ItemId, WorkflowEvent)> {
        held(&self.recorded).clone()
    }

    pub fn reconciled(&self) -> Vec<(String, String)> {
        self.recorded()
            .into_iter()
            .filter_map(|(_, event)| match event {
                WorkflowEvent::Reconciled { field, action, .. } => Some((field, action)),
                _ => None,
            })
            .collect()
    }
}

#[async_trait]
impl EventSink for FakeSink {
    async fn deliver(&self, event: &ExternalEvent) -> Result<usize, sync::Error> {
        if held(&self.refuse).as_deref() == Some(event.id.as_str()) {
            return Err(sync::Error::Sink("kernel is down".into()));
        }
        if !held(&self.waiting).contains(&event.subject) {
            return Ok(0);
        }
        held(&self.delivered).push(event.clone());
        Ok(1)
    }

    async fn trigger(&self, event: &ExternalEvent) -> Result<usize, sync::Error> {
        if !held(&self.triggers).contains(&event.kind) {
            return Ok(0);
        }
        held(&self.triggered).push(event.clone());
        Ok(1)
    }

    async fn announce_at(
        &self,
        event: &ExternalEvent,
        item: &ItemId,
        version: u64,
        told: &[WorkflowEvent],
    ) -> Result<Announced, sync::Error> {
        let waited = held(&self.waiting).contains(&event.subject);
        if !waited && !held(&self.triggers).contains(&event.kind) {
            return Ok(Announced::Unheard);
        }
        if !self.record_at(item, version, told).await? {
            return Ok(Announced::Overtaken);
        }
        held(if waited { &self.delivered } else { &self.triggered }).push(event.clone());
        Ok(Announced::Heard)
    }

    async fn record_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool, sync::Error> {
        if let Some((item, between)) = held(&self.between).pop_front() {
            self.store.append(&item, &between)?;
        }
        if self.store.append_at(item, version, events)?.is_none() {
            return Ok(false);
        }
        held(&self.recorded).extend(events.iter().map(|event| (item.clone(), event.clone())));
        Ok(true)
    }

    async fn record(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<(), sync::Error> {
        self.store.append(item, events)?;
        held(&self.recorded).extend(events.iter().map(|event| (item.clone(), event.clone())));
        Ok(())
    }
}

pub const DESK: &str = "desk";
pub const LINE: &str = "line";
pub const DESK_CONNECTION: &str = "desk1";
pub const LINE_CONNECTION: &str = "line1";

pub fn config() -> SyncConfig {
    SyncConfig::from_values("10", "100", "5", "2", "30")
}

pub struct Harness {
    pub fake: &'static Fake,
    pub store: Arc<Store>,
    pub sink: Arc<FakeSink>,
    pub view: Arc<StoreView>,
    pub tokens: Arc<MemoryTokenStore>,
    pub sync: Synchronizer,
}

fn record(id: &str, capabilities: &[&str]) -> ConnectionRecord {
    ConnectionRecord {
        id: id.into(),
        provider: "fake".into(),
        label: id.into(),
        account: None,
        capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
        settings: json!({}),
    }
}

pub async fn harness_on(store: Arc<Store>, fake: &'static Fake) -> Harness {
    harness_with(store, fake, config()).await
}

pub async fn harness_with(store: Arc<Store>, fake: &'static Fake, config: SyncConfig) -> Harness {
    store.save_connection(&record(DESK_CONNECTION, &[DESK])).unwrap();
    store.save_connection(&record(LINE_CONNECTION, &[LINE])).unwrap();
    let tokens = Arc::new(MemoryTokenStore::new());
    for id in [DESK_CONNECTION, LINE_CONNECTION] {
        tokens.save(&ConnectionId::from(id), &Grant::bearer("tok")).await.unwrap();
    }
    let keeper = TokenKeeper::new(tokens.clone(), Arc::new(FakeHttp::new()), Arc::new(FixedClock::at_second(1_000)));
    let provider: &'static dyn Provider = fake;
    let connectors = Arc::new(Connectors::with_providers(&[provider], Arc::new(FakeHttp::new()), keeper));
    let sink = Arc::new(FakeSink::new(store.clone()));
    let view = Arc::new(StoreView::new(store.clone()));
    view.set_policy("flow", declared(json!({})));
    let sync = Synchronizer::new(
        store.clone(),
        connectors,
        sink.clone(),
        view.clone(),
        Arc::new(Mutex::new(domain::Breaker::default())),
        config,
    );
    Harness { fake, store, sink, view, tokens, sync }
}

pub fn fields() -> Value {
    let ticket = json!({ "action": TICKET, "args": { "id": "$subject" } });
    json!({
        "status": {
            "on": "ticket", "local": "status", "read": ticket, "remote": "/status", "rule": "event",
            "event": "desk.status.changed", "reapply": { "action": MOVE, "args": { "id": "$subject", "status": "$local" } },
        },
        "flag": {
            "on": "ticket", "local": "impediment", "read": ticket, "remote": "/flag/on", "rule": "local",
            "event": "desk.flag.changed",
            "reapply": { "action": FLAG, "args": { "id": "$subject", "on": "$local", "reason": "$reason" } },
        },
        "stage": {
            "on": "job", "local": "state", "read": { "action": JOB, "args": { "job": "$subject" } }, "remote": "/state",
            "event": { "shipped": "line.job.shipped", "closed": "line.job.closed", "*": "line.job.updated" },
            "done": ["shipped", "closed"],
        },
        "batch": {
            "on": "batch", "local": "state", "when": "waiting", "read": { "action": BATCH, "args": { "batch": "$subject" } },
            "remote": "/state", "event": { "passed": "line.batch.finished", "failed": "line.batch.finished" },
            "done": ["passed", "failed"],
        },
    })
}

pub fn declared(more: Value) -> ReconcilePolicy {
    let mut fields = fields();
    for (name, field) in more.as_object().into_iter().flatten() {
        let mut merged = fields[name].clone();
        match (merged.as_object_mut(), field) {
            (Some(known), Value::Object(changed)) => known.extend(changed.clone()),
            _ => merged = field.clone(),
        }
        fields[name] = merged;
    }
    ReconcilePolicy::from_workflow(&fields)
}

pub async fn harness() -> Harness {
    harness_on(Arc::new(Store::in_memory(0).unwrap()), Fake::leaked()).await
}

impl Harness {
    pub fn item(&self, id: &str) -> WorkItem {
        self.store.item(&ItemId::from(id)).unwrap().unwrap()
    }

    pub fn add(&self, id: &str, events: &[WorkflowEvent]) {
        self.store.append(&ItemId::from(id), events).unwrap();
    }

    pub fn sync_connectors(&self) -> Arc<Connectors> {
        self.sync.connectors().clone()
    }

    pub fn queue(&self, batch: Result<Vec<ExternalEvent>, ActionError>) {
        self.fake.world().batches.push_back(batch);
    }
}

pub fn created(id: &str, input: Value) -> WorkflowEvent {
    WorkflowEvent::ItemCreated { id: ItemId::from(id), workflow: "flow".into(), parent: None, input }
}

pub fn call(item: &str, seq: u64, action: &str, connection: &str, args: Value, value: Value) -> [WorkflowEvent; 2] {
    let key = IdempotencyKey::new(item, "s", None, seq, 1);
    let effect = Effect::ConnectorCall(Call {
        capability: action.split('.').next().unwrap_or_default().into(),
        action: action.into(),
        connection: Some(connection.into()),
        args,
        operation: None,
    });
    [
        WorkflowEvent::EffectRequested(EffectRequest::new(key.clone(), effect)),
        WorkflowEvent::EffectResolved { key, outcome: EffectOutcome::Ok { value } },
    ]
}

pub fn wait(item: &str, seq: u64, kind: &str, filter: Value) -> WorkflowEvent {
    let key = IdempotencyKey::new(item, "s", None, seq, 1);
    WorkflowEvent::EffectRequested(EffectRequest::new(
        key,
        Effect::WaitEvent { kind: kind.into(), filter, timeout: None },
    ))
}

pub fn standard_item(h: &Harness, id: &str) {
    let source = json!({ "sources": [{ "kind": "ticket", "subject": "K-1" }] });
    let mut events = vec![created(id, source), WorkflowEvent::StatusSet("Doing".into())];
    let reference = json!({ "kind": "job", "subject": "J-7", "state": "open", "connection": LINE_CONNECTION });
    events.extend(call(
        id,
        1,
        "line.start",
        LINE_CONNECTION,
        json!({}),
        json!({ "ref": "J-7", "reference": reference }),
    ));
    h.add(id, &events);
    let mut world = h.fake.world();
    world.tickets.insert("K-1".into(), ("Doing".into(), false));
    world.jobs.insert("J-7".into(), "open".into());
}

pub fn event(id: &str, connection: &str, kind: &str, subject: &str, data: Value, second: i64) -> ExternalEvent {
    ExternalEvent {
        id: id.into(),
        connection: ConnectionId::from(connection),
        capability: Capability::from(kind.split('.').next().unwrap_or_default()),
        kind: kind.into(),
        subject: subject.into(),
        data,
        at: jiff::Timestamp::from_second(second).unwrap(),
        scope: String::new(),
        aliases: Vec::new(),
    }
}
