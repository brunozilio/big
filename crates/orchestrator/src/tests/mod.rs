mod acting;
mod anchored;
mod application;
mod budget;
mod capacity;
mod catalog;
mod control;
mod deadlines;
mod defaults;
mod delivered;
mod factory;
mod flow;
mod generic;
mod kill;
mod layered_modules;
mod late;
mod lost;
mod labels;
mod lease;
mod links;
mod overrun;
mod places;
mod policy;
mod repos;
mod restart;
mod scoped;
mod messages;
mod servers;
mod trail;
pub(crate) mod retired;
mod space;
mod started_code;
mod triggers;
mod two;
mod unbound;
mod versions;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_engine::{AgentEngine, EngineError, EventSink, RunHandle};
use async_trait::async_trait;
use connectors::descriptor::object;
use connectors::oauth::Dialect;
use connectors::{
    AccountOption, ActionError, ActionSpec, AuthSpec, Connectors, Credentials, DeviceApp, EventSpec, FakeHttp, FixedClock,
    Grant,
    Http, MemoryTokenStore, Provider, ProviderDescriptor, TokenKeeper, TokenStore,
};
use domain::connection::{Capability, ConnectionId, ProviderKey};
use domain::workflow::{ItemId, WorkItem};
use domain::{AgentAsk, AskId, AskKind, Decision, EngineEvent, ModelOption, PromptRequest, RunId, SessionId};
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};

use crate::{Config, Handle, Limits, Orchestrator, Resources, Timeouts, git};

pub enum Reply {
    Answer(Value),
    Fail(ActionError),
    Hang,
}

#[derive(Debug, Default)]
pub struct FakeProvider {
    replies: Mutex<HashMap<String, VecDeque<String>>>,
    errors: Mutex<HashMap<String, VecDeque<ActionError>>>,
    hangs: Mutex<HashMap<String, usize>>,
    answers: Mutex<HashMap<String, Value>>,
    shaped: Mutex<HashMap<String, ActionSpec>>,
    catalog: Mutex<Vec<EventSpec>>,
    pub calls: Mutex<Vec<(String, Value, String)>>,
}

const ACTIONS: [&str; 22] = [
    "desk.issue",
    "desk.schema",
    "desk.projects",
    "desk.create_issue",
    "desk.update_issue",
    "desk.link_issues",
    "code.open_proposal",
    "line.runs",
    "window.create",
    "window.update",
    "window.get",
    "desk.comment",
    "desk.transition",
    "desk.set_impediment",
    "line.run",
    "code.merge",
    "vault.lease",
    "vault.lease_callback",
    "design.frame",
    "code.comment",
    "desk.close",
    "calendar.holidays",
];

impl FakeProvider {
    pub fn leaked() -> &'static FakeProvider {
        Box::leak(Box::new(FakeProvider::default()))
    }

    pub fn then(&self, action: &str, reply: Reply) {
        match reply {
            Reply::Answer(value) => {
                self.replies.lock().expect("lock").entry(action.into()).or_default().push_back(value.to_string());
            }
            Reply::Fail(error) => self.errors.lock().expect("lock").entry(action.into()).or_default().push_back(error),
            Reply::Hang => *self.hangs.lock().expect("lock").entry(action.into()).or_default() += 1,
        }
    }

    pub fn declare(&self, events: Value) {
        *self.catalog.lock().expect("lock") = connectors::catalog::read("fake", &events).expect("catalog");
    }

    pub fn always(&self, action: &str, value: Value) {
        self.answers.lock().expect("lock").insert(action.into(), value);
    }

    pub fn shape(&self, spec: ActionSpec) {
        self.shaped.lock().expect("lock").insert(spec.name.clone(), spec);
    }

    pub fn count(&self, action: &str) -> usize {
        self.calls.lock().expect("lock").iter().filter(|(name, _, _)| name == action).count()
    }

    pub fn keys(&self, action: &str) -> Vec<String> {
        let calls = self.calls.lock().expect("lock");
        calls.iter().filter(|(name, _, _)| name == action).map(|(_, _, key)| key.clone()).collect()
    }
}

#[async_trait]
impl Provider for FakeProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            key: ProviderKey::from("fake"),
            name: "Fake".into(),
            logo: "<svg/>".into(),
            capabilities: vec![
                Capability::from("desk"),
                Capability::from("line"),
                Capability::from("code"),
                Capability::from("vault"),
                Capability::from("window"),
                Capability::from("design"),
                Capability::from("calendar"),
            ],
            auth: AuthSpec::Device(DeviceApp {
                client_id: "c".into(),
                client_secret: None,
                device_endpoint: "https://login.test/device".into(),
                token_endpoint: "https://login.test/token".into(),
                scopes: Vec::new(),
                start_fields: Vec::new(),
                dialect: Dialect::Form,
            }),
            actions: ACTIONS
                .iter()
                .map(|name| {
                    let shaped = self.shaped.lock().expect("lock").get(*name).cloned();
                    shaped.unwrap_or_else(|| declared(ActionSpec::read(name, object(&[], &[]), json!({}), looked())))
                })
                .collect(),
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
        let count = {
            let mut calls = self.calls.lock().expect("lock");
            calls.push((action.to_owned(), args.clone(), key.to_owned()));
            calls.iter().filter(|(name, _, _)| name == action).count()
        };
        let hang = self.hangs.lock().expect("lock").get_mut(action).is_some_and(|left| {
            let hanging = *left > 0;
            *left = left.saturating_sub(1);
            hanging
        });
        if hang {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
        if let Some(error) = self.errors.lock().expect("lock").get_mut(action).and_then(VecDeque::pop_front) {
            return Err(error);
        }
        if let Some(text) = self.replies.lock().expect("lock").get_mut(action).and_then(VecDeque::pop_front) {
            return Ok(serde_json::from_str(&text).expect("json"));
        }
        Ok(self.answers.lock().expect("lock").get(action).cloned().unwrap_or_else(|| json!({ "n": count, "key": key })))
    }

    async fn accounts(&self, _http: &dyn Http, _creds: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
        Ok(Vec::new())
    }

    fn catalog(&self, _language: domain::Language) -> Vec<EventSpec> {
        self.catalog.lock().expect("lock").clone()
    }
}

#[derive(Debug, Default)]
pub struct EngineState {
    pub requests: Mutex<Vec<PromptRequest>>,
    pub hold: AtomicBool,
    pub ask: AtomicBool,
    pub keeps_going: AtomicBool,
    pub limited: AtomicBool,
    pub cancels: std::sync::atomic::AtomicUsize,
    pub hold_resumed: AtomicBool,
    pub live: std::sync::atomic::AtomicUsize,
    pub write: Mutex<Option<String>>,
    pub answers: Mutex<Vec<(AskId, Decision)>>,
    pub unheard: Mutex<Vec<domain::said::Said>>,
}

#[derive(Debug, Clone, Default)]
pub struct FakeEngine {
    pub state: Arc<EngineState>,
}

impl FakeEngine {
    pub fn requests(&self) -> Vec<PromptRequest> {
        let all = self.state.requests.lock().expect("lock").clone();
        all.into_iter()
            .filter(|request| !request.session.command.is_some_and(domain::SessionCommand::is_chore))
            .collect()
    }

    pub fn chores(&self, command: domain::SessionCommand) -> Vec<PromptRequest> {
        let all = self.state.requests.lock().expect("lock").clone();
        all.into_iter().filter(|request| request.session.command == Some(command)).collect()
    }

    pub fn titled(&self) -> Vec<PromptRequest> {
        let all = self.state.requests.lock().expect("lock").clone();
        all.into_iter().filter(|request| request.session.command == Some(domain::SessionCommand::Title)).collect()
    }

    pub fn runs(&self) -> usize {
        self.requests().iter().filter(|request| request.session.command.is_none()).count()
    }
}

struct Over(Arc<EngineState>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakeRun {
    cancelled: Arc<AtomicBool>,
    answer: std::sync::mpsc::Sender<Decision>,
    state: Arc<EngineState>,
}

impl RunHandle for FakeRun {
    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.state.cancels.fetch_add(1, Ordering::SeqCst);
    }

    fn answer(&mut self, ask: &AskId, decision: &Decision) {
        self.state.answers.lock().expect("lock").push((ask.clone(), decision.clone()));
        let _ = self.answer.send(decision.clone());
    }
}

fn commit_file(cwd: &Path, name: &str) {
    std::fs::write(cwd.join(name), "mudou").expect("write");
    for args in [vec!["add", "-A"], vec!["commit", "-qm", "agente"]] {
        let _ = platform::git::command(cwd).args(["-c", "user.email=a@b", "-c", "user.name=a"]).args(args).output();
    }
}

impl AgentEngine for FakeEngine {
    fn models(&self) -> Vec<ModelOption> {
        Vec::new()
    }

    fn unheard(&self, session: &str) -> Vec<domain::said::Said> {
        if session == "s1" { self.state.unheard.lock().expect("lock").clone() } else { Vec::new() }
    }

    fn start(
        &self,
        _run: RunId,
        request: &PromptRequest,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn RunHandle>, EngineError> {
        let number = {
            let mut requests = self.state.requests.lock().expect("lock");
            requests.push(request.clone());
            let chore = |request: &PromptRequest| request.session.command.is_some_and(domain::SessionCommand::is_chore);
            requests.iter().filter(|request| !chore(request)).count()
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let (answer, answers) = std::sync::mpsc::channel();
        let (state, request, stop) = (Arc::clone(&self.state), request.clone(), Arc::clone(&cancelled));
        state.live.fetch_add(1, Ordering::SeqCst);
        let over = Over(Arc::clone(&state));
        std::thread::spawn(move || {
            let _over = over;
            let run = RunId::new();
            let session = request.session.resume.clone().unwrap_or_else(|| SessionId(format!("s{number}")));
            sink.emit(run, EngineEvent::SessionStarted(session));
            sink.emit(run, EngineEvent::Checkpoint(u32::try_from(number).unwrap_or(0)));
            if request.session.command.is_some() {
                let answer = match request.session.command {
                    Some(domain::SessionCommand::Title) => Some(domain::ChoreAnswer::Title("Loja virtual".into())),
                    Some(domain::SessionCommand::Recap) => {
                        Some(domain::ChoreAnswer::Recap("Plano pronto; falta aprovar.".into()))
                    }
                    _ => None,
                };
                if let Some(answer) = answer {
                    sink.emit(run, EngineEvent::Chore(answer));
                }
                sink.emit(run, EngineEvent::Completed { duration_ms: 0, cost_usd: None });
                return;
            }
            let resumed = request.prompt.text == crate::agent::RESUME;
            let holding = || (if resumed { &state.hold_resumed } else { &state.hold }).load(Ordering::SeqCst);
            let held = holding();
            if let Some(name) = state.write.lock().expect("lock").clone() {
                commit_file(&request.session.cwd, &name);
            }
            while held && holding() && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            if state.ask.load(Ordering::SeqCst) {
                let ask =
                    AgentAsk { id: AskId(format!("ask-{number}")), kind: AskKind::Plan { plan: "o plano".into() } };
                let id = ask.id.clone();
                sink.emit(run, EngineEvent::Asked(ask));
                let mut decision = None;
                while !stop.load(Ordering::SeqCst) && decision.is_none() {
                    decision = answers.recv_timeout(Duration::from_millis(10)).ok();
                }
                if let Some(decision) = decision.filter(|_| state.keeps_going.load(Ordering::SeqCst)) {
                    sink.emit(run, EngineEvent::Answered { ask: id, decision });
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    return;
                }
            }
            if stop.load(Ordering::SeqCst) {
                return;
            }
            if !request.policy.budgets.is_empty() && metered(&sink, run, &request) {
                return;
            }
            if state.limited.load(Ordering::SeqCst) {
                sink.emit(run, EngineEvent::Failure(domain::FailureKind::UsageLimit { resets_at: None }));
                sink.emit(run, EngineEvent::Failed("HTTP 400: You have reached the limit.".into()));
                return;
            }
            if request.prompt.text.contains("a equipe pede permissão") {
                let team = agent_engine::team::Team::named(&request.session.cwd.join(".equipe"), "t");
                let _ = team.open("s");
                let _ = team.join("tester", domain::team::Member::default());
                agent_engine::team::lead_inbox::watch(&team, request.host.credentials.client);
                let asked = domain::team::Protocol::PermissionRequest {
                    request_id: "r1".into(),
                    from: "tester".into(),
                    tool_name: "Bash".into(),
                    description: "rodar a migração".into(),
                    rememberable: false,
                };
                let _ = team.send(domain::team::LEAD, "tester", &asked.text(), None);
            }
            if request.prompt.text.contains("chame a equipe") {
                let mail = domain::inbox::Notice::new("teammate tester", "terminei a parte da equipe");
                agent_engine::tools::inbox::push(request.host.credentials.client, mail);
            }
            sink.emit(run, EngineEvent::TextDelta(format!("feito {number}")));
            sink.emit(run, EngineEvent::StructuredOutput(json!({ "run": number })));
            sink.emit(run, EngineEvent::Completed { duration_ms: 0, cost_usd: None });
        });
        Ok(Box::new(FakeRun { cancelled, answer, state: Arc::clone(&self.state) }))
    }
}

pub const CALL_USD: f64 = 0.4;

fn metered(sink: &Arc<dyn EventSink>, run: RunId, request: &PromptRequest) -> bool {
    let budgets = &request.policy.budgets;
    let price = if request.prompt.text == crate::agent::RESUME { CALL_USD / 4.0 } else { CALL_USD };
    let unpriced = domain::budget::Unpriced::Block;
    if let Err(refused) = domain::budget::first_refusal(budgets, domain::billing::Cost::default(), unpriced) {
        sink.emit(run, EngineEvent::Failure((&refused).into()));
        sink.emit(run, EngineEvent::Failed(refused.to_string()));
        return true;
    }
    let usage = domain::billing::ModelUsage { estimated_cost_usd: Some(price), ..Default::default() };
    sink.emit(run, EngineEvent::Usage(usage));
    let spent = domain::billing::Cost::priced(Some(price), domain::billing::Basis::Api);
    match domain::budget::first_refusal(budgets, spent, unpriced) {
        Ok(()) => false,
        Err(refused) => {
            sink.emit(run, EngineEvent::Failure((&refused).into()));
            sink.emit(run, EngineEvent::Failed(refused.to_string()));
            true
        }
    }
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub engine: FakeEngine,
    pub provider: &'static FakeProvider,
    pub git: bool,
    pub parallel: usize,
    pub sync: bool,
    pub focused: bool,
    pub vault: bool,
    pub builtins: Vec<(&'static str, &'static str)>,
    pub platform: crate::platform_events::Table,
    pub database: Option<String>,
}

pub const BRANCHES: &str = r#"import { slugOf } from "sdk/flow.js";

export function branches(asked) {
  const item = asked.item || {};
  const lane = item.type === "Urgent" ? "urgent" : "lane";
  const head = `${lane}/${item.origin ? item.origin.subject : item.id}-${slugOf(item.title || "")}`;
  if (asked.repository?.kind === "plain") return { head, label: lane };
  return { head, base: "next", label: lane, steps: [{ from: "next", into: "main" }] };
}
"#;

pub const DELIVERING: &str = r#"import { step } from "sdk";

export const proposal = { schema_version: 1, kind: "bid", url: "url", done: { merged: true }, source: "proposal", via: "code" };

export const open = step({
  name: "open",
  delivers: proposal,
  async run(ctx) {
    return ctx.pass({ bid: "o/r#1", url: "https://code.test/1" });
  },
});
"#;

pub const SERVER: &str = "http://127.0.0.1:9";

pub const WORKER: &str =
    "---\nname: worker\npermissionMode: auto\nmodel: auto\ntools: [Read, Edit]\n---\nVocê trabalha.";

impl World {
    pub fn new() -> World {
        let world = World {
            dir: tempfile::tempdir().expect("dir"),
            engine: FakeEngine::default(),
            provider: FakeProvider::leaked(),
            git: false,
            parallel: 4,
            sync: false,
            focused: false,
            vault: false,
            builtins: Vec::new(),
            platform: crate::platform_events::EVENTS,
            database: None,
        };
        world.write("agents/worker.md", WORKER);
        world
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    pub fn write(&self, path: &str, text: &str) {
        let file = self.repo().join(brand::DIR).join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }

    pub fn workflow(&self, name: &str, body: &str) {
        self.write(&format!("workflows/{name}.ts"), body);
    }

    pub fn init_git(&mut self) {
        let repo = self.repo();
        std::fs::write(repo.join("README"), "oi").expect("write");
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["add", "-A"],
            vec!["commit", "-qm", "início"],
            vec!["branch", "develop"],
        ] {
            let done =
                platform::git::command(&repo).args(["-c", "user.email=a@b", "-c", "user.name=a"]).args(args).output();
            assert!(done.is_ok_and(|done| done.status.success()));
        }
        self.git = true;
    }

    pub fn store(&self) -> Arc<Store> {
        if let Some(url) = &self.database {
            let target = database::Target { url: url.clone(), ca_file: String::new() };
            let database = database::Database::postgres(&target).expect("database");
            return Arc::new(Store::with_database(database.scoped("store", 6), 0).expect("store"));
        }
        Arc::new(Store::open(&self.dir.path().join("app.db"), 0).expect("store"))
    }

    pub async fn start(&self) -> Handle {
        self.start_with(|_| {}).await
    }

    pub async fn start_with(&self, change: impl FnOnce(&mut Config)) -> Handle {
        let store = self.store();
        let record = ConnectionRecord {
            id: "c1".into(),
            provider: "fake".into(),
            label: "Fake".into(),
            account: Some("me".into()),
            capabilities: vec!["desk".into(), "line".into(), "code".into(), "window".into(), "design".into()],
            settings: json!({}),
        };
        store.save_connection(&record).expect("connection");
        if self.vault {
            let vault = ConnectionRecord { id: "vault1".into(), capabilities: vec!["vault".into()], ..record };
            store.save_connection(&vault).expect("vault connection");
        }
        let tokens = Arc::new(MemoryTokenStore::new());
        for id in ["c1", "vault1", "days"] {
            tokens.save(&ConnectionId::from(id), &Grant::bearer("tok")).await.expect("grant");
        }
        let keeper = TokenKeeper::new(tokens, Arc::new(FakeHttp::new()), Arc::new(FixedClock::at_second(1_000)));
        let provider: &'static dyn Provider = self.provider;
        let hub = Arc::new(Connectors::with_providers(&[provider], Arc::new(FakeHttp::new()), keeper));
        let mut listed: Vec<String> = content::builtin_files("").into_iter().map(|(path, _)| path.to_owned()).collect();
        listed.extend(self.builtins.iter().map(|(path, _)| (*path).to_owned()));
        let extra = self.builtins.clone();
        let builtin: crate::Builtin = Arc::new(move |path: &str| {
            let found = extra.iter().find(|(known, _)| *known == path).map(|(_, text)| (*text).to_owned());
            found.or_else(|| content::builtin_text(path))
        });
        let resources = Resources::new(Some(self.repo().join(brand::DIR)), None, builtin).listing(listed);
        let mut config = Config::new(store, hub, Arc::new(self.engine.clone()), self.dir.path().join("data"))
            .with_resources(resources)
            .with_limits(Limits { max_parallel_items: self.parallel, ..limits() })
            .with_server(SERVER)
            .with_schedules(crate::Schedules { enabled: false, ..crate::Schedules::from_config() });
        config.mail = Some(crate::mail::Post::new(Arc::clone(&config.store), Arc::clone(&config.connectors)));
        config.platform = self.platform;
        if self.git {
            config.repo = Some(self.repo());
        }
        if !self.sync {
            config = config.without_sync();
        }
        if self.focused {
            config = config.focused();
        }
        change(&mut config);
        Orchestrator::start(config).expect("start")
    }
}

pub fn limits() -> Limits {
    Limits {
        max_parallel_items: 4,
        retry: domain::effect::RetryPolicy {
            max: 4,
            initial: Duration::from_millis(5),
            max_interval: Duration::from_millis(20),
            multiplier: 2.0,
            jitter: 0.1,
        },
        timeouts: Timeouts {
            agent: Duration::from_secs(60),
            exec: Duration::from_secs(60),
            call: Duration::from_secs(60),
        },
        ask_timeout: Duration::from_secs(60),
    }
}

pub const PATIENCE: Duration = Duration::from_secs(120);

pub async fn eventually<T>(mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        if let Some(found) = probe() {
            return Some(found);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn until(handle: &Handle, id: &ItemId, check: impl Fn(&WorkItem) -> bool) -> WorkItem {
    let reached = eventually(|| handle.item(id).ok().flatten().filter(|item| check(item))).await;
    reached.unwrap_or_else(|| panic!("the item never got there: {:?}", handle.item(id)))
}

pub async fn ended(handle: &Handle, id: &ItemId) -> WorkItem {
    until(handle, id, WorkItem::is_ended).await
}

pub async fn first_ask(handle: &Handle) -> crate::PendingAsk {
    eventually(|| handle.asks().first().cloned()).await.unwrap_or_else(|| panic!("no question ever reached a person"))
}

pub async fn crash(handle: Handle) {
    let shared = Arc::downgrade(&handle.shared);
    drop(handle);
    let stopped = eventually(|| (shared.strong_count() == 0).then_some(())).await;
    assert!(stopped.is_some(), "the crashed kernel never let go of its state");
}

pub fn output(item: &WorkItem) -> Value {
    match &item.ending {
        Some(domain::workflow::Ending::Finished { output, .. }) => output.clone(),
        other => panic!("the item did not finish: {other:?}"),
    }
}

fn declared(mut action: ActionSpec) -> ActionSpec {
    if action.name == "desk.close" {
        action.permission.default = domain::operation::Initial::Deny;
    }
    action
}

pub(super) fn looked() -> domain::operation::Profile {
    use domain::operation::{Kind, Profile, Reversible, Risk};
    Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, false, false)
}
