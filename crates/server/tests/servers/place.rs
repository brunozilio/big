#![allow(dead_code, reason = "each test file uses its own part")]


use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_engine::fake::FakeEngine;
use connectors::{Connectors, FixedClock, Grant, Provider, TokenKeeper, TokenStore};
use database::{Database, Target};
use domain::connection::ConnectionId;
use domain::{EngineEvent, ModelOption, SessionId};
use orchestrator::{Config, Orchestrator};
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};

use crate::support;

pub const SOON: Duration = Duration::from_secs(30);

pub struct Place {
    url: String,
    schema: String,
    storage: objects::testing::Place,
}

fn run(url: &str, sql: &str) {
    let admin = Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() }).expect("the database");
    admin.write(|conn| conn.batch(sql)).expect("the statement runs");
}

impl Place {
    pub fn new() -> Option<Place> {
        let url = platform::environment::var("DATABASE_TEST_URL").filter(|url| !url.is_empty())?;
        let schema = format!("s_{}", uuid::Uuid::new_v4().simple());
        run(&url, &format!("CREATE SCHEMA {schema}"));
        Some(Place { url, schema, storage: objects::testing::Place::start() })
    }

    pub fn database(&self, scope: &str) -> Database {
        let joint = if self.url.contains('?') { '&' } else { '?' };
        let url = format!("{}{joint}options=-csearch_path%3D{}", self.url, self.schema);
        Database::postgres(&Target { url, ca_file: String::new() }).expect("the database").scoped(scope, 4)
    }

    pub fn run(&self, sql: &str) {
        run(&self.url, &format!("SET search_path TO {}; {sql}", self.schema));
    }

    pub fn texts(&self, sql: &str) -> Vec<String> {
        self.database("read").read(|conn| conn.all(sql, &[])).expect("read")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        run(&self.url, &format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema));
    }
}

pub struct Asked {
    pub script: Vec<EngineEvent>,
    pub delay: Duration,
    pub reachable: bool,
    pub lease: Duration,
    pub own_disk: bool,
    pub capacity: usize,
    pub workflows: Vec<(&'static str, &'static str)>,
}

impl Default for Asked {
    fn default() -> Self {
        Asked { script: support::script(), delay: Duration::ZERO, reachable: true, lease: Duration::from_secs(4), own_disk: false, capacity: 0, workflows: Vec::new() }
    }
}

pub fn long(texts: usize) -> Asked {
    let mut script = vec![EngineEvent::SessionStarted(SessionId(support::SESSION.into()))];
    script.extend((0..texts).map(|at| EngineEvent::TextDelta(format!("parte {at} "))));
    script.push(EngineEvent::Completed { duration_ms: 0, cost_usd: None });
    Asked { script, delay: Duration::from_millis(200), ..Asked::default() }
}

pub struct Server {
    pub address: SocketAddr,
    pub engine: FakeEngine,
    pub hub: browser::Hub,
    pub peers: server::Peers,
    pub store: Arc<Store>,
    pub dir: tempfile::TempDir,
    client: app::Client,
    kernel: Orchestrator,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    served: Option<tokio::task::JoinHandle<()>>,
    runtime: Option<tokio::runtime::Runtime>,
}

struct Made {
    backend: server::Backend,
    engine: FakeEngine,
    hub: browser::Hub,
    peers: server::Peers,
    store: Arc<Store>,
    client: app::Client,
    handle: orchestrator::Handle,
}

fn connection() -> ConnectionRecord {
    ConnectionRecord {
        id: "c1".into(),
        provider: "fake".into(),
        label: "Fake".into(),
        account: Some("eu".into()),
        capabilities: vec!["desk".into(), "code".into(), "belts".into()],
        settings: json!({}),
    }
}

fn providers() -> Vec<Arc<dyn Provider>> {
    let fake: &'static dyn Provider = Box::leak(Box::new(support::FakeProvider::default()));
    let (picky, web, handoff): (&'static dyn Provider, &'static dyn Provider, &'static dyn Provider) =
        (&support::Picky, &support::Web, &support::Handoff);
    let all = [fake, picky, web, handoff].into_iter();
    all.map(|provider| Arc::new(connectors::providers::Shared(provider)) as Arc<dyn Provider>).collect()
}

async fn made(place: &Place, asked: &Asked, data: PathBuf, address: SocketAddr) -> Made {
    let repo = support::repo(data.parent().expect("folder"));
    for (name, text) in &asked.workflows {
        std::fs::write(repo.join(brand::DIR).join("workflows").join(name), text).expect("workflow");
    }
    std::fs::create_dir_all(&data).expect("data");
    let store = Arc::new(Store::with_database(place.database("store"), 0).expect("store"));
    let redactor = connectors::redaction::redactor(std::iter::empty::<&dyn Provider>());
    let apps = place.database("app").hearing_with(store.database());
    let services = app::LocalServices::on_server(&data, Some(apps), redactor).expect("services");
    let mut services = services.with_secrets_key([7; 32]).expect("secrets");
    let engine = FakeEngine::new(vec![ModelOption::new("m1", "Modelo Um")], asked.script.clone()).with_delay(asked.delay);
    services.engine = Arc::new(engine.clone());
    store.save_connection(&connection()).expect("connection");
    let tokens = Arc::new(server::VaultTokens::new(Arc::clone(&services.secrets)));
    tokens.save(&ConnectionId::from("c1"), &Grant::bearer("tok")).await.expect("grant");
    let http = Arc::new(support::http());
    let keeper = TokenKeeper::new(tokens, http.clone(), Arc::new(FixedClock::at_second(1_000)));
    let connectors = Arc::new(Connectors::from_providers(providers(), http, keeper));
    let client = app::Client::builder().services(services.clone()).build().expect("client");
    let keyed = Arc::new(app::KeyedEngine::new(services.clone()));
    let builtin: orchestrator::Builtin = Arc::new(content::builtin_text);
    let listed = content::builtin_files("").into_iter().map(|(path, _)| path.to_owned()).collect();
    let resources = orchestrator::Resources::new(Some(repo.join(brand::DIR)), None, builtin).listing(listed);
    let objects = match asked.own_disk {
        true => objects::Objects::folder(&data),
        false => objects::Objects::remote(&data, place.storage.remote("")),
    };
    let objects = server::storage::guarded(objects, &store);
    let mut config = Config::new(Arc::clone(&store), Arc::clone(&connectors), keyed.clone(), data.clone())
        .with_objects(objects.clone())
        .with_resources(resources)
        .with_mail(orchestrator::mail::Post::new(Arc::clone(&store), Arc::clone(&connectors)))
        .without_sync();
    config.repo = Some(repo);
    if asked.capacity > 0 {
        config.capacity = asked.capacity;
        config.limits.max_parallel_items = 64;
    }
    let handle = Orchestrator::start(config).expect("start");
    let timing = server::Timing { lease: asked.lease, renew: asked.lease / 4 };
    let reach = asked.reachable.then(|| format!("http://{address}"));
    let peers = server::Peers::among(&store, &services, reach, timing).expect("peers");
    let hub = browser::Hub::new();
    let screens = screens::Screens::new();
    hub.showing(screens.clone());
    let backend = server::Backend {
        orchestrator: (*handle).clone(),
        store: Arc::clone(&store),
        connectors,
        client: client.clone(),
        engine: Some(keyed),
        data,
        browser: hub.clone(),
        screens,
        objects,
        peers: peers.clone(),
    };
    Made { backend, engine, hub, peers, store, client, handle }
}

impl Server {
    pub async fn start(place: &Place, asked: Asked) -> Server {
        let dir = tempfile::tempdir().expect("dir");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.set_nonblocking(true).expect("nonblocking");
        let address = listener.local_addr().expect("address");
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build().expect("runtime");
        let made = {
            let _inside = runtime.enter();
            made(place, &asked, dir.path().join("data"), address).await
        };
        let kernel = (*made.handle).clone();
        let Made { backend, engine, hub, peers, store, client, handle } = made;
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let served = runtime.spawn(async move {
            let stopped = async move {
                let _ = stopped.await;
            };
            server::serve(listener, backend, support::BUNDLE, (stopped, false)).await.expect("served");
            drop(handle);
        });
        let (stop, served, runtime) = (Some(stop), Some(served), Some(runtime));
        Server { address, engine, hub, peers, store, dir, client, kernel, stop, served, runtime }
    }

    pub async fn known(&self) {
        self.known_as(support::SESSION).await;
    }

    pub async fn known_as(&self, session: &str) {
        let resumed = SessionId(session.to_owned());
        let folder = std::fs::canonicalize(self.dir.path().join("repo")).expect("repo");
        let client = self.client.clone();
        let run = move || {
            let model = client.models().expect("models").remove(0);
            let session = client.session(folder, model).resume(resumed);
            session.send("oi").expect("run").for_each(drop);
        };
        tokio::task::spawn_blocking(run).await.expect("ran");
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub async fn sent(&self, path: &str, body: Value) -> reqwest::Response {
        let sent = reqwest::Client::new().post(self.url(path)).json(&body).send();
        tokio::time::timeout(SOON, sent).await.expect("in time").expect("sent")
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let answer = self.sent(path, body).await;
        (answer.status().as_u16(), answer.json().await.unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        let asked = reqwest::Client::new().get(self.url(path)).send();
        let answer = tokio::time::timeout(SOON, asked).await.expect("in time").expect("asked");
        (answer.status().as_u16(), answer.json().await.unwrap_or(Value::Null))
    }

    pub async fn session(&self) -> Value {
        let (status, value) = self.get(&format!("/api/sessions/{}", support::SESSION)).await;
        assert_eq!(status, 200, "{value}");
        value
    }

    pub async fn message(&self, text: &str) -> (u16, Value) {
        self.post(&format!("/api/sessions/{}/messages", support::SESSION), json!({ "text": text })).await
    }

    pub fn prompts(&self) -> Vec<String> {
        let chores = |request: &domain::PromptRequest| request.session.command.is_some();
        let asked = self.engine.requests().into_iter().filter(|request| !chores(request));
        asked.map(|request| request.prompt.text).collect()
    }

    pub async fn steered(&self, wanted: &[&str]) {
        until("the steers arrive", || async { self.engine.steers() == wanted }).await;
    }

    pub async fn prompted(&self, wanted: &[&str]) {
        until("the prompts arrive", || async { self.prompts() == wanted }).await;
    }

    pub fn kill(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }

    pub fn ask_to_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    pub async fn stopped(&mut self) {
        let served = self.served.take().expect("serving");
        tokio::time::timeout(SOON, served).await.expect("in time").expect("served");
    }

    pub fn create(&self, title: &str) -> String {
        let _inside = self.runtime.as_ref().expect("running").enter();
        let input = json!({ "title": title, "text": title, "creator": "local", "owner": "local" });
        self.kernel.create_item("default", input).expect("item").to_string()
    }

    pub fn run(&self, workflow: &str, input: Value) -> String {
        let _inside = self.runtime.as_ref().expect("running").enter();
        self.kernel.create_item(workflow, input).expect("item").to_string()
    }

    pub fn node(&self) -> &str {
        self.store.node()
    }

    pub fn bearer(&self) -> String {
        let file = self.dir.path().join("data").join(server::CLI_TOKEN_FILE);
        std::fs::read_to_string(file).map(|text| text.trim().to_owned()).unwrap_or_default()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.ask_to_stop();
        self.kill();
    }
}

pub async fn until<F: Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    let give_up = Instant::now() + SOON;
    while !check().await {
        assert!(Instant::now() < give_up, "never: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
