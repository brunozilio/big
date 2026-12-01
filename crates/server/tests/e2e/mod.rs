#![allow(clippy::expect_used, clippy::panic, dead_code, reason = "a failed setup step stops the test")]

pub mod agents;
pub mod flow;
pub mod forge;
pub mod desk;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use connectors::{Connectors, FixedClock, Grant, MemoryTokenStore, Provider, TokenKeeper, TokenStore};
use domain::connection::ConnectionId;
use http_body_util::BodyExt;
use orchestrator::{Config, Handle, Limits, Orchestrator, Resources, Timeouts};
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};
use tower::ServiceExt;

use agents::Agents;
use forge::Forge;
use desk::Desk;

pub const CODE: &str = "code";
pub const PATIENCE: Duration = Duration::from_secs(180);

const CATALOG: &str = include_str!("catalog.json");

pub fn declared(capability: &str) -> Vec<connectors::ActionSpec> {
    let catalog: serde_json::Value = serde_json::from_str(CATALOG).expect("the test catalog reads");
    serde_json::from_value(catalog[capability].clone()).expect("the test catalog lists actions")
}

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

pub const RECONCILE: &str = r#"
const issue = { action: "desk.issue", args: { issue: "$subject" } };
const finished = ["passed", "failed", "cancelled", "skipped"];
export const reconcile = {
  status: { on: "issue", local: "status", read: issue, remote: "/status", rule: "event", event: "desk.status.changed",
    reapply: { action: "desk.transition", args: { issue: "$subject", status: "$local" } } },
  impediment: { on: "issue", local: "impediment", read: issue, remote: "/impediment/on", rule: "local", event: "desk.impediment.changed",
    reapply: { action: "desk.set_impediment", args: { issue: "$subject", on: "$local", reason: "$reason" } } },
  proposal: { on: "proposal", local: "state", read: { action: "code.proposal", args: { bid: "$subject" } }, remote: "/state",
    event: { merged: "code.bid.merged", closed: "code.bid.closed", "*": "code.bid.updated" }, done: ["merged", "closed"] },
  belt: { on: "run", local: "state", when: "waiting", read: { action: "belts.run", args: { run: "$subject" } }, remote: "/state",
    event: Object.fromEntries([...finished.map((state) => [state, "belts.run.finished"]), ["waiting", "belts.deployment.waiting"]]), done: finished },
};
"#;

pub const DELIVERY: &str = r#"
import { workflow, step, chat, markdown, actions } from "sdk";
import { reconcile } from "../reconcile.js";

const talk = (s) => (s.session ? [chat(s.session)] : []);
const proposal = { schema_version: 1, kind: "bid", url: "url", done: { merged: true }, source: "proposal", via: "code" };

const plan = step({
  name: "plan",
  view: talk,
  async run(ctx) {
    const done = await ctx.agent("planner", `Planeje: ${ctx.item.title}`, { mode: "plan" });
    return ctx.pass({ session: done.session, plan: done.text });
  },
});

const ticket = step({
  name: "ticket",
  provides: "issue",
  async run(ctx) {
    const origin = ctx.item.origin;
    if (origin) return ctx.pass({ issue: origin.subject, created: false });
    const made = await ctx.call("desk", "create_issue", { project: "K", title: ctx.item.title });
    return ctx.pass({ issue: made.ref, created: true });
  },
});

const develop = step({
  name: "develop",
  view: talk,
  async run(ctx) {
    const done = await ctx.agent("developer", `Implemente: ${ctx.item.title}`, { worktree: ctx.item.branch ?? ctx.item.id });
    return ctx.pass({ session: done.session });
  },
});

const open = step({
  name: "open",
  delivers: proposal,
  async run(ctx) {
    const made = await ctx.call("code", "open_proposal", { head: ctx.item.branch, title: ctx.item.title });
    return ctx.pass({ bid: made.ref, url: made.url });
  },
});

const trial = step({
  name: "trial",
  async run(ctx) {
    const listed = await ctx.call("belts", "runs", { ref: ctx.item.branch });
    const target = { capability: "belts", action: "run", args: { run: listed[0].ref } };
    const run = await ctx.poll(target, 50, { until: { state: ["passed", "failed"] } });
    return run.state === "passed" ? ctx.pass({ run: run.ref, state: run.state }) : ctx.fail({ error: run.state });
  },
});

const review = step({
  name: "review",
  async run(ctx) {
    const answer = await ctx.waitHuman([markdown("Revisar?"), actions(["approve"])]);
    return ctx.pass({ by: answer.action });
  },
});

const merge = step({
  name: "merge",
  async run(ctx) {
    await ctx.waitHuman([markdown("Integrar?"), actions(["merge"])]);
    const opened = ctx.output("open");
    const done = await ctx.call("code", "merge", { bid: opened.bid });
    return ctx.pass({ bid: opened.bid, url: opened.url, merged: done.merged, sha: done.sha });
  },
});

export default workflow({
  name: "default",
  reconcile,
  accepts: ["issue", "text"],
  statuses: ["A fazer", "Fazendo", "Revisando", "Feito"],
  steps: [plan(), ticket(), develop({ status: "Fazendo" }), open(), trial(), review(), merge({ doneStatus: "Feito" })],
});
"#;

pub const PLANNER: &str = "---\nname: planner\npermissionMode: plan\nmodel: auto\n---\nVocê planeja.";

pub const DEVELOPER: &str = "---\nname: developer\nlabel: Developer\navatar:\n  shape: squircle\n  color: \"#3b82f6\"\npermissionMode: auto\nmodel: auto\n---\nVocê desenvolve.";

pub struct Hub {
    pub dir: tempfile::TempDir,
    pub forge: &'static Forge,
    pub desk: &'static Desk,
    pub agents: Agents,
}

pub struct Server {
    pub handle: Handle,
    pub router: Router,
    pub store: Arc<Store>,
}

fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=a@b", "-c", "user.name=a"])
        .args(args)
        .output()
        .expect("git");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
}

fn limits() -> Limits {
    Limits {
        max_parallel_items: 4,
        retry: domain::effect::RetryPolicy {
            max: 3,
            initial: Duration::from_millis(5),
            max_interval: Duration::from_millis(20),
            multiplier: 2.0,
            jitter: 0.1,
        },
        timeouts: Timeouts {
            agent: Duration::from_secs(120),
            exec: Duration::from_secs(60),
            call: Duration::from_secs(30),
        },
        ask_timeout: Duration::from_secs(120),
    }
}

fn sync_config() -> sync::SyncConfig {
    sync::SyncConfig {
        fast_poll: Duration::from_millis(100),
        slow_poll: Duration::from_millis(200),
        reconcile_every: Duration::from_millis(300),
        seen_retention: Duration::from_secs(3600),
        ended_retention: None,
        concurrency: 4,
        retry: domain::effect::RetryPolicy {
            max: u32::MAX,
            initial: Duration::from_millis(50),
            max_interval: Duration::from_millis(200),
            ..domain::effect::RetryPolicy::default()
        },
    }
}

impl Hub {
    pub fn new() -> Hub {
        let dir = tempfile::tempdir().expect("dir");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo");
        std::fs::write(repo.join("README.md"), "oi\n").expect("readme");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "início"]);
        git(&repo, &["branch", "develop"]);
        std::fs::create_dir_all(dir.path().join("data")).expect("data");
        let hub = Hub { dir, forge: Forge::leaked(), desk: Desk::leaked(), agents: Agents::default() };
        hub.write("reconcile.js", RECONCILE);
        hub.write("workflows/default.ts", DELIVERY);
        hub.write("agents/planner.md", PLANNER);
        hub.write("agents/developer.md", DEVELOPER);
        hub
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn write(&self, path: &str, text: &str) {
        let file = self.repo().join(brand::DIR).join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    }

    fn connections(store: &Store) {
        let code = ConnectionRecord {
            id: CODE.into(),
            provider: forge::KEY.into(),
            label: "Código".into(),
            account: Some("agente".into()),
            capabilities: vec!["code".into(), "belts".into()],
            settings: json!({}),
        };
        let issues = ConnectionRecord {
            id: desk::CONNECTION.into(),
            provider: desk::KEY.into(),
            label: "Tarefas".into(),
            account: Some("agente".into()),
            capabilities: vec!["desk".into(), "tests".into()],
            settings: json!({ "project": "K" }),
        };
        for record in [code, issues] {
            store.save_connection(&record).expect("connection");
        }
    }

    pub async fn start(&self) -> Server {
        let data = self.data();
        let services = app::LocalServices::with_engine(Arc::new(self.agents.clone())).kept_in(&data);
        let client = app::Client::builder().services(services.clone()).build().expect("client");
        let keyed = Arc::new(app::KeyedEngine::new(services));
        let store = Arc::new(Store::open(&data.join("app.db"), 0).expect("store"));
        Hub::connections(&store);
        let tokens = Arc::new(MemoryTokenStore::new());
        for id in [CODE, desk::CONNECTION] {
            tokens.save(&ConnectionId::from(id), &Grant::bearer("tok")).await.expect("grant");
        }
        let http: Arc<dyn connectors::Http> = Arc::new(connectors::FakeHttp::new());
        let keeper = TokenKeeper::new(tokens, Arc::clone(&http), Arc::new(FixedClock::at_second(1_000)));
        let fake: &'static dyn Provider = self.desk;
        let forge: &'static dyn Provider = self.forge;
        let providers: Vec<Arc<dyn Provider>> =
            vec![Arc::new(connectors::providers::Shared(forge)), Arc::new(connectors::providers::Shared(fake))];
        let connectors = Arc::new(Connectors::from_providers(providers, http, keeper));
        let listed = content::builtin_files("").into_iter().map(|(path, _)| path.to_owned()).collect();
        let builtin: orchestrator::Builtin = Arc::new(content::builtin_text);
        let resources = Resources::new(Some(self.repo().join(brand::DIR)), None, builtin).listing(listed);
        let mut config = Config::new(Arc::clone(&store), Arc::clone(&connectors), keyed.clone(), data.clone())
            .with_resources(resources)
            .with_limits(limits())
            .with_sync_config(sync_config());
        config.repo = Some(self.repo());
        let handle = Orchestrator::start(config).expect("start");
        let objects = objects::Objects::folder(&data);
        let backend = server::Backend {
            orchestrator: (*handle).clone(),
            store: Arc::clone(&store),
            connectors,
            client,
            engine: Some(keyed),
            data,
            browser: browser::Hub::new(),
            screens: screens::Screens::new(),
            objects,
            peers: server::Peers::alone(),
        };
        let (router, _) = server::app(backend, &[], 7998);
        Server { handle, router, store }
    }
}

impl Server {
    pub async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path).header("host", "127.0.0.1:7998");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = self.router.clone().oneshot(request.body(body).expect("request")).await.expect("response");
        let status = response.status();
        let bytes = response.into_body().collect().await.expect("body").to_bytes();
        let value =
            serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, value)
    }

    pub async fn get(&self, path: &str) -> Value {
        let (status, value) = self.send(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {value}");
        value
    }

    pub async fn post(&self, path: &str, body: Value) -> Value {
        let (status, value) = self.send(Method::POST, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    pub async fn item(&self, id: &str) -> Value {
        let items = self.get("/api/items").await;
        items.as_array().and_then(|all| all.iter().find(|item| item["id"] == id)).cloned().unwrap_or(Value::Null)
    }

    pub async fn until(&self, id: &str, what: &str, check: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while tokio::time::Instant::now() < deadline {
            let item = self.item(id).await;
            if check(&item) {
                return item;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{what} never happened: {}", self.item(id).await)
    }

    pub async fn asks(&self, id: &str) -> Vec<orchestrator::PendingAsk> {
        self.handle.asks().into_iter().filter(|ask| ask.item.as_str() == id).collect()
    }

    pub async fn ask(&self, id: &str, what: &str) -> orchestrator::PendingAsk {
        let found = eventually(|| self.handle.asks().into_iter().find(|ask| ask.item.as_str() == id)).await;
        match found {
            Some(found) => found,
            None => panic!("the agent never asked {what}: {}", self.item(id).await),
        }
    }

    pub async fn respond(&self, ask: &orchestrator::PendingAsk, response: Value) {
        let session = ask.session.clone().expect("the ask has a session");
        let body = json!({ "event": ask.ask.id.0, "response": response });
        self.post(&format!("/api/sessions/{session}/respond"), body).await;
    }

    pub async fn input(&self, id: &str, step: &str, action: &str, payload: Value) {
        self.post(&format!("/api/items/{id}/steps/{step}/input"), json!({ "action": action, "payload": payload }))
            .await;
    }

    pub async fn create(&self, body: Value) -> String {
        let item = self.post("/api/items", body).await;
        item["id"].as_str().expect("id").to_owned()
    }

    pub async fn approve_plan(&self, id: &str) {
        let ask = self.ask(id, "the plan").await;
        assert!(matches!(ask.ask.kind, domain::AskKind::Plan { .. }), "{ask:?}");
        self.until(id, "the plan asks", |item| item["group"] == "you").await;
        self.respond(&ask, json!({ "kind": "plan", "decision": "approve" })).await;
        self.approve_cases(id).await;
    }

    pub async fn approve_cases(&self, id: &str) {
        let item = self.item(id).await;
        let has = item["steps"].as_array().is_some_and(|steps| steps.iter().any(|step| step["id"] == "cases"));
        if !has {
            return;
        }
        self.until(id, "the test cases wait", |item| waiting_on(item, "cases")).await;
        self.input(id, "cases", "approve_cases", json!({})).await;
    }

    pub async fn stop(self) {
        drop(self.handle);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub fn step<'a>(item: &'a Value, id: &str) -> &'a Value {
    item["steps"].as_array().and_then(|steps| steps.iter().find(|step| step["id"] == id)).unwrap_or(&Value::Null)
}

pub fn waiting_on(item: &Value, id: &str) -> bool {
    item["group"] == "you" && step(item, id)["state"] == "waiting_human"
}
