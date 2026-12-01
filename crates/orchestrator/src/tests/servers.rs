use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use domain::effect::{Effect, EffectOutcome};
use domain::workflow::{StepState, WorkflowEvent};
use serde_json::json;

use super::restart::event;
use super::*;

static SCHEMAS: AtomicU64 = AtomicU64::new(0);

struct Schema {
    admin: String,
    name: String,
}

fn ran(admin: &str, sql: &str) -> bool {
    let target = database::Target { url: admin.to_owned(), ca_file: String::new() };
    let database = database::Database::postgres(&target).expect("the test server");
    database.write(|conn| conn.batch(sql)).is_ok()
}

impl Drop for Schema {
    fn drop(&mut self) {
        let drop = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.name);
        let _ = (0..5).any(|_| ran(&self.admin, &drop));
    }
}

pub(super) struct Cloud {
    pub world: World,
    parallel: std::sync::atomic::AtomicUsize,
    pub capacity: std::sync::atomic::AtomicUsize,
    pub storage: Option<objects::testing::Place>,
    pub places: Mutex<crate::places::Settings>,
    started: Mutex<Vec<std::sync::Weak<crate::shared::Shared>>>,
    _schema: Option<Schema>,
}

impl Cloud {
    fn of(world: World, schema: Option<Schema>) -> Cloud {
        Cloud {
            world,
            parallel: 4.into(),
            capacity: 0.into(),
            storage: None,
            places: Mutex::new(crate::places::Settings::from_config()),
            started: Mutex::default(),
            _schema: schema,
        }
    }

    pub fn data(&self, name: &str) -> PathBuf {
        self.world.dir.path().join(format!("data-{name}"))
    }

    pub fn files() -> Option<Cloud> {
        Some(Cloud::of(World::new(), None))
    }

    pub fn postgres() -> Option<Cloud> {
        let admin = std::env::var("DATABASE_TEST_URL").ok().filter(|url| !url.trim().is_empty())?;
        let number = SCHEMAS.fetch_add(1, Ordering::Relaxed);
        let name = format!("orq_{}_{}_{number}", std::process::id(), crate::shared::now_ms());
        assert!(ran(&admin, &format!("CREATE SCHEMA {name}")));
        let joint = if admin.contains('?') { '&' } else { '?' };
        let mut world = World::new();
        world.database = Some(format!("{admin}{joint}options=-csearch_path%3D{name}"));
        Some(Cloud::of(world, Some(Schema { admin, name })))
    }

    pub async fn server(&self, name: &str) -> Server {
        let engine = FakeEngine::default();
        engine.state.hold.store(self.world.engine.state.hold.load(Ordering::SeqCst), Ordering::SeqCst);
        engine.state.hold_resumed.store(self.world.engine.state.hold_resumed.load(Ordering::SeqCst), Ordering::SeqCst);
        engine.state.ask.store(self.world.engine.state.ask.load(Ordering::SeqCst), Ordering::SeqCst);
        engine.state.keeps_going.store(self.world.engine.state.keeps_going.load(Ordering::SeqCst), Ordering::SeqCst);
        let own = engine.clone();
        let data = self.data(name);
        let storage = self.storage.as_ref().map(|place| objects::Objects::remote(&data, place.remote("")));
        let places = self.places.lock().expect("places").clone();
        let kernel = self
            .world
            .start_with(|config| {
                config.engine = Arc::new(own);
                config.data = data;
                config.places = places;
                if let Some(storage) = storage {
                    config.objects = storage;
                }
                config.capacity = self.capacity.load(Ordering::SeqCst);
                config.limits.max_parallel_items = self.parallel.load(Ordering::SeqCst);
                config.servers = Some(sync::Servers {
                    holder: name.to_owned(),
                    hold: Duration::from_secs(8),
                    renew: Duration::from_millis(300),
                    scan: Duration::from_millis(250),
                });
            })
            .await;
        self.started.lock().expect("started").push(Arc::downgrade(&kernel.shared));
        Server { kernel, engine }
    }

    pub async fn over(self) {
        let started = std::mem::take(&mut *self.started.lock().expect("started"));
        let gone = || started.iter().all(|shared| shared.strong_count() == 0);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !gone() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(gone(), "a server that stopped never let go of its state");
    }

    pub fn doomed(&self, name: &str) -> Doomed {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
        let server = tokio::task::block_in_place(|| runtime.block_on(self.server(name)));
        Doomed { server, runtime }
    }

    pub fn lapse(&self, name: &str) {
        let store = self.world.store();
        let lapsed = store
            .database()
            .write(|conn| conn.execute("UPDATE claims SET until = 0 WHERE name = ?1", database::args![name]))
            .expect("claims");
        assert_eq!(lapsed, 1);
    }
}

pub(super) struct Server {
    pub kernel: Handle,
    pub engine: FakeEngine,
}

pub(super) struct Doomed {
    pub server: Server,
    runtime: tokio::runtime::Runtime,
}

impl Doomed {
    pub fn die(self) -> Handle {
        self.runtime.shutdown_background();
        self.server.kernel
    }

    pub fn stay(&self, folder: &Path) -> Result<Option<crate::places::Stay>, String> {
        self.runtime.block_on(self.server.kernel.stay(folder, "ana"))
    }

    pub fn create(&self, workflow: &str, input: Value) -> ItemId {
        let _inside = self.runtime.enter();
        self.server.kernel.create_item(workflow, input).expect("item")
    }
}

macro_rules! scenarios {
    ($($name:ident),+ $(,)?) => {
        mod on_files {
            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $name() {
                    if let Some(cloud) = super::Cloud::files() {
                        super::$name(&cloud).await;
                        cloud.over().await;
                    }
                }
            )+
        }

        mod on_postgres {
            $(
                #[tokio::test(flavor = "multi_thread")]
                #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
                async fn $name() {
                    if let Some(cloud) = super::Cloud::postgres() {
                        super::$name(&cloud).await;
                        cloud.over().await;
                    }
                }
            )+
        }
    };
}

pub(super) use scenarios;

scenarios!(
    each_item_runs_on_one_server_whoever_created_it,
    an_item_of_a_dead_server_is_adopted_and_goes_on,
    an_exec_interrupted_by_a_server_death_waits_for_a_person,
    an_exec_that_declares_its_retry_runs_again_by_itself,
    two_answers_to_one_question_count_once,
    two_servers_create_one_item_for_a_schedule_slot_and_one_for_an_event,
    a_cancel_from_the_other_server_stops_the_agent,
    a_kill_from_the_other_server_stops_the_command,
    an_event_delivered_to_another_server_reaches_the_wait,
    a_question_is_answered_from_another_server_once,
    a_budget_question_is_answered_from_another_server,
    a_server_that_loses_the_claim_stops_and_another_goes_on,
    the_concurrency_limit_counts_every_server,
    a_result_is_kept_while_others_write_the_same_item,
    an_item_that_ended_stays_ended,
    a_child_and_its_parent_finish_across_servers,
    a_rerun_from_another_server_reaches_the_blocked_effect,
    what_an_item_told_before_its_server_died_is_still_followed_up,
    a_server_that_stops_in_order_hands_its_items_over_at_once,
    a_server_that_is_leaving_starts_nothing_new_and_finishes_what_it_has,
    what_another_server_wrote_before_our_own_write_is_still_heard,
    an_answer_given_while_nobody_runs_the_agent_reaches_the_one_that_adopts_it,
    turns_of_two_servers_started_together_do_not_all_pass_the_ceiling,
);

pub(super) fn single(name: &str, body: &str) -> String {
    format!(
        "import {{ workflow, step, actions }} from \"sdk\";\nconst only = step({{ name: \"only\", async run(ctx) {{ {body} }} }});\nexport default workflow({{ name: \"{name}\", steps: [only()] }});\n"
    )
}

fn exec(cloud: &Cloud, name: &str, options: &str) -> (PathBuf, PathBuf) {
    let log = cloud.world.dir.path().join(format!("{name}.log"));
    let marker = cloud.world.dir.path().join(format!("{name}.marker"));
    let command = format!(
        "printf run >> {log}; if [ -f {marker} ]; then printf done; else touch {marker}; sleep 60; printf late >> {log}; fi",
        log = log.display(),
        marker = marker.display()
    );
    let body = format!("const r = await ctx.exec({}{options}); return ctx.pass({{ out: r.stdout }});", json!(command));
    cloud.world.workflow(name, &single(name, &body));
    (log, marker)
}

pub(super) const HUMAN: &str = "const a = await ctx.waitHuman([actions([\"approve\"])]); return ctx.pass({ chose: a.action });";

const PATIENT: Duration = Duration::from_secs(60);

pub(super) async fn soon<T>(mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + PATIENT;
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(tokio::time::Instant::now() < deadline, "it never happened");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn each_item_runs_on_one_server_whoever_created_it(cloud: &Cloud) {
    let log = cloud.world.dir.path().join("once.log");
    let body = format!(
        "await ctx.exec('printf \"' + ctx.item.input.n + ' \" >> {}'); return ctx.pass({{}});",
        log.display()
    );
    cloud.world.workflow("once", &single("once", &body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let mut heard = b.kernel.subscribe();
    let mut ids = Vec::new();
    for n in 0..6 {
        let server = if n % 2 == 0 { &a } else { &b };
        ids.push(server.kernel.create_item("once", json!({ "title": "t", "n": n })).expect("item"));
    }
    for id in &ids {
        ended(&b.kernel, id).await;
    }
    let text = std::fs::read_to_string(&log).expect("log");
    let mut seen: Vec<&str> = text.split_whitespace().collect();
    seen.sort_unstable();
    assert_eq!(seen, ["0", "1", "2", "3", "4", "5"], "each command ran once");
    let created_by_a = |event: &crate::OrchestratorEvent| matches!(event, crate::OrchestratorEvent::ItemChanged { item, .. } if item == &ids[0]);
    soon(|| std::iter::from_fn(|| heard.try_recv().ok()).any(|event| created_by_a(&event)).then_some(())).await;
}

async fn an_item_of_a_dead_server_is_adopted_and_goes_on(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    let doomed = cloud.doomed("a");
    let id = doomed.create("human", json!({ "title": "t" }));
    let b = cloud.server("b").await;
    until(&b.kernel, &id, WorkItem::waiting_human).await;
    assert!(!b.kernel.shared.running(&id), "its owner still lives");
    let _dead = doomed.die();
    soon(|| b.kernel.shared.running(&id).then_some(())).await;
    b.kernel.human_input(&id, "only", "approve", json!({})).expect("answer");
    let item = ended(&b.kernel, &id).await;
    assert_eq!(output(&item)["data"], json!({ "chose": "approve" }));
    assert_eq!(item.steps[0].attempt, 1);
}

async fn an_exec_interrupted_by_a_server_death_waits_for_a_person(cloud: &Cloud) {
    let (log, marker) = exec(cloud, "risky", "");
    let doomed = cloud.doomed("a");
    let id = doomed.create("risky", json!({ "title": "t" }));
    soon(|| marker.exists().then_some(())).await;
    let _dead = doomed.die();
    let b = cloud.server("b").await;
    let item = until(&b.kernel, &id, |item| item.impediment.is_some()).await;
    assert!(!item.is_ended());
    assert_eq!(item.steps[0].state, StepState::WaitingHuman);
    assert_eq!(std::fs::read_to_string(&log).expect("log"), "run", "it did not run twice");
    b.kernel.rerun(&id).await.expect("rerun");
    let item = ended(&b.kernel, &id).await;
    assert_eq!(output(&item)["data"], json!({ "out": "done" }));
    assert_eq!(std::fs::read_to_string(&log).expect("log"), "runrun");
}

async fn an_exec_that_declares_its_retry_runs_again_by_itself(cloud: &Cloud) {
    let (log, marker) = exec(cloud, "steady", ", { retry: { max: 3 } }");
    let doomed = cloud.doomed("a");
    let id = doomed.create("steady", json!({ "title": "t" }));
    soon(|| marker.exists().then_some(())).await;
    let _dead = doomed.die();
    let b = cloud.server("b").await;
    let item = ended(&b.kernel, &id).await;
    assert_eq!(output(&item)["data"], json!({ "out": "done" }));
    assert_eq!(std::fs::read_to_string(&log).expect("log"), "runrun");
}

async fn two_answers_to_one_question_count_once(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    for _ in 0..4 {
        let id = a.kernel.create_item("human", json!({ "title": "t" })).expect("item");
        until(&b.kernel, &id, WorkItem::waiting_human).await;
        let answer = |server: &Server| {
            let (kernel, id) = ((*server.kernel).clone(), id.clone());
            tokio::task::spawn_blocking(move || kernel.human_input(&id, "only", "approve", json!({})).is_ok())
        };
        let (first, second) = tokio::join!(answer(&a), answer(&b));
        let counted = usize::from(first.expect("a")) + usize::from(second.expect("b"));
        assert_eq!(counted, 1, "one answer is taken and the other is told it came late");
        let item = ended(&b.kernel, &id).await;
        assert_eq!(item.inputs.len(), 1);
        let resolved = b.kernel.shared.store.events(&id, 0).expect("events");
        let answers = resolved.iter().filter(|(_, event)| matches!(event, WorkflowEvent::HumanInput { .. })).count();
        assert_eq!(answers, 1);
    }
}

async fn two_servers_create_one_item_for_a_schedule_slot_and_one_for_an_event(cloud: &Cloud) {
    cloud.world.workflow(
        "daily",
        "import { workflow, on } from \"sdk\";\nexport default workflow({ name: \"daily\", triggers: [on(\"schedule\", { cron: \"0 9 * * *\" })], async run(ctx) { return await ctx.waitHuman([]); } });",
    );
    cloud.world.workflow(
        "born",
        "import { workflow, on } from \"sdk\";\nexport default workflow({ name: \"born\", triggers: [on(\"line.run.finished\", {})], async run(ctx) { return await ctx.waitHuman([]); } });",
    );
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let now: jiff::Zoned = "2026-11-30T09:00:10[UTC]".parse().expect("moment");
    let tick = |server: &Server| {
        let (kernel, now) = ((*server.kernel).clone(), now.clone());
        tokio::task::spawn_blocking(move || kernel.tick_schedules(&now).expect("tick"))
    };
    let (first, second) = tokio::join!(tick(&a), tick(&b));
    assert_eq!(first.expect("a") + second.expect("b"), 1);
    let happened = event("e1", "line.run.finished", json!({ "run": "r1" }));
    let fire = |server: &Server| {
        let (kernel, happened) = ((*server.kernel).clone(), happened.clone());
        tokio::task::spawn_blocking(move || kernel.trigger(&happened).expect("trigger"))
    };
    let (first, second) = tokio::join!(fire(&a), fire(&b));
    assert_eq!(first.expect("a") + second.expect("b"), 1);
    let items = a.kernel.shared.store.items().expect("items");
    let mut made: Vec<&str> = items.iter().map(|item| item.workflow.as_str()).collect();
    made.sort_unstable();
    assert_eq!(made, ["born", "daily"]);
    for item in &items {
        let events = a.kernel.shared.store.events(&item.id, 0).expect("events");
        let births = events.iter().filter(|(_, event)| matches!(event, WorkflowEvent::ItemCreated { .. })).count();
        assert_eq!(births, 1);
    }
}

pub(super) const AGENT: &str = "const r = await ctx.agent(\"worker\", \"faça\"); return ctx.pass({ session: r.session });";

fn in_session(item: &WorkItem) -> bool {
    item.effects.values().any(|entry| entry.progress["session"].is_string())
}

async fn a_cancel_from_the_other_server_stops_the_agent(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    until(&b.kernel, &id, in_session).await;
    b.kernel.cancel(&id).expect("cancel");
    soon(|| (a.engine.state.cancels.load(Ordering::SeqCst) > 0).then_some(())).await;
    soon(|| (!a.kernel.shared.running(&id)).then_some(())).await;
    assert!(a.kernel.item(&id).expect("item").expect("kept").is_cancelled());
    assert_eq!(b.engine.runs(), 0);
}

async fn a_kill_from_the_other_server_stops_the_command(cloud: &Cloud) {
    let (log, marker) = exec(cloud, "long", "");
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("long", json!({ "title": "t" })).expect("item");
    soon(|| marker.exists().then_some(())).await;
    b.kernel.kill(&id).expect("kill");
    soon(|| (!a.kernel.shared.running(&id)).then_some(())).await;
    let item = a.kernel.item(&id).expect("item").expect("kept");
    assert!(item.is_cancelled());
    assert!(item.effects.values().all(|entry| entry.outcome == Some(EffectOutcome::Cancelled)));
    assert_eq!(std::fs::read_to_string(&log).expect("log"), "run");
}

async fn an_event_delivered_to_another_server_reaches_the_wait(cloud: &Cloud) {
    let body = "const e = await ctx.event(\"line.run.finished\", { run: \"r1\" }); return ctx.pass({ id: e.id });";
    cloud.world.workflow("event", &single("event", body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("event", json!({ "title": "t" })).expect("item");
    let waits = |item: &WorkItem| item.pending_effects().any(|one| matches!(one.effect, Effect::WaitEvent { .. }));
    until(&b.kernel, &id, waits).await;
    let other = event("e0", "line.run.finished", json!({ "run": "r2" }));
    assert_eq!(b.kernel.deliver_event(&other).expect("other"), 0);
    let wanted = event("e1", "line.run.finished", json!({ "run": "r1" }));
    assert_eq!(b.kernel.deliver_event(&wanted).expect("wanted"), 1);
    assert_eq!(b.kernel.deliver_event(&wanted).expect("again"), 0);
    assert_eq!(output(&ended(&a.kernel, &id).await)["data"], json!({ "id": "e1" }));
}

async fn a_question_is_answered_from_another_server_once(cloud: &Cloud) {
    cloud.world.engine.state.ask.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    let asked = first_ask(&b.kernel).await;
    assert_eq!(asked.item, id);
    let decision = Decision::Approve(domain::PermissionMode::Auto);
    b.kernel.answer_ask(&asked.ask.id, &decision).expect("answer");
    assert!(b.kernel.answer_ask(&asked.ask.id, &decision).is_err(), "it was answered");
    let item = ended(&a.kernel, &id).await;
    assert!(item.is_finished());
    let heard = a.engine.state.answers.lock().expect("answers").clone();
    assert_eq!(heard, [(asked.ask.id.clone(), decision)], "the run that asked heard it once");
    soon(|| (a.kernel.asks().is_empty() && b.kernel.asks().is_empty()).then_some(())).await;
}

async fn a_budget_question_is_answered_from_another_server(cloud: &Cloud) {
    let body = "const r = await ctx.agent(\"worker\", \"faça\", { budgetUsd: 0.3, onBudget: \"ask\" }); return ctx.pass({ text: r.text });";
    cloud.world.workflow("spending", &single("spending", body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("spending", json!({ "title": "t" })).expect("item");
    let asked = first_ask(&b.kernel).await;
    b.kernel.answer_ask(&asked.ask.id, &Decision::Allow).expect("answer");
    assert!(ended(&b.kernel, &id).await.is_finished());
    assert_eq!((a.engine.runs(), b.engine.runs()), (2, 0));
}

async fn a_server_that_loses_the_claim_stops_and_another_goes_on(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    until(&b.kernel, &id, in_session).await;
    let stale = crate::ownership::held(&a.kernel.shared, &id).expect("owned by a");
    cloud.lapse(&format!("item/{id}"));
    soon(|| (a.engine.state.cancels.load(Ordering::SeqCst) > 0).then_some(())).await;
    let refused = store::fence::inside(Some(stale), || {
        a.kernel.shared.append_open(&id, &[WorkflowEvent::StatusSet("stale".into())], || {})
    });
    assert!(refused.is_err_and(|error| error.lost()), "what the former owner writes is refused");
    let item = ended(&b.kernel, &id).await;
    assert!(item.is_finished());
    assert_eq!(item.status, None);
    assert_eq!(a.engine.state.cancels.load(Ordering::SeqCst), a.engine.runs(), "every run of the former owner was stopped");
    soon(|| (a.engine.state.live.load(Ordering::SeqCst) == 0).then_some(())).await;
    let requests = [a.engine.requests(), b.engine.requests()].concat();
    let resumed = requests.iter().filter(|request| request.prompt.text == crate::agent::RESUME).count();
    assert_eq!((requests.len(), resumed), (2, 1), "the second run resumes the first");
}

async fn the_concurrency_limit_counts_every_server(cloud: &Cloud) {
    cloud.parallel.store(1, Ordering::SeqCst);
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let first = a.kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    until(&a.kernel, &first, in_session).await;
    let second = b.kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    until(&b.kernel, &second, |item| item.pending_effects().count() == 1).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    assert_eq!((a.engine.runs(), b.engine.runs()), (1, 0), "the other server waits for the only place");
    a.engine.state.hold.store(false, Ordering::SeqCst);
    b.engine.state.hold.store(false, Ordering::SeqCst);
    ended(&a.kernel, &first).await;
    ended(&b.kernel, &second).await;
    assert_eq!((a.engine.runs(), b.engine.runs()), (1, 1));
}

async fn a_result_is_kept_while_others_write_the_same_item(cloud: &Cloud) {
    let body = "for (let n = 0; n < 5; n += 1) await ctx.exec(\"sleep 0.1; printf x\"); return ctx.pass({});";
    cloud.world.workflow("busy", &single("busy", body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("busy", json!({ "title": "t" })).expect("item");
    let (kernel, noisy) = ((*b.kernel).clone(), id.clone());
    let noise = tokio::task::spawn_blocking(move || {
        let mut written = 0;
        let until = std::time::Instant::now() + PATIENCE;
        let going = || kernel.item(&noisy).ok().flatten().is_some_and(|item| !item.is_ended());
        while std::time::Instant::now() < until && going() {
            std::thread::sleep(Duration::from_millis(5));
            let named = [WorkflowEvent::Named { title: format!("n{written}") }];
            written += usize::from(kernel.record(&noisy, &named).is_ok());
        }
        written
    });
    let item = ended(&a.kernel, &id).await;
    assert!(noise.await.expect("noise") > 0);
    assert!(item.is_finished());
    let events = a.kernel.shared.store.events(&id, 0).expect("events");
    let resolved = events.iter().filter(|(_, event)| matches!(event, WorkflowEvent::EffectResolved { .. })).count();
    assert_eq!(resolved, 5, "each result was kept once");
    assert_eq!(a.kernel.shared.store.load(&id).expect("rebuilt"), a.kernel.item(&id).expect("kept"));
}

async fn an_item_that_ended_stays_ended(cloud: &Cloud) {
    let body = "await ctx.exec(\"sleep 0.2\"); return ctx.pass({});";
    cloud.world.workflow("short", &single("short", body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    for wait in [0_u64, 150, 250, 350] {
        let id = a.kernel.create_item("short", json!({ "title": "t" })).expect("item");
        tokio::time::sleep(Duration::from_millis(wait)).await;
        b.kernel.cancel(&id).expect("cancel");
        soon(|| (!a.kernel.shared.running(&id)).then_some(())).await;
        let events = a.kernel.shared.store.events(&id, 0).expect("events");
        let ends = |event: &WorkflowEvent| {
            matches!(event, WorkflowEvent::Finished { .. } | WorkflowEvent::Cancelled { .. })
        };
        assert_eq!(events.iter().filter(|(_, event)| ends(event)).count(), 1, "{events:?}");
        let titled = |event: &WorkflowEvent| matches!(event, WorkflowEvent::Named { .. });
        let later = events.iter().skip_while(|(_, event)| !ends(event)).skip(1);
        let after = later.filter(|(_, event)| !titled(event)).count();
        assert_eq!(after, 0, "nothing is written after the end: {events:?}");
    }
}

async fn a_child_and_its_parent_finish_across_servers(cloud: &Cloud) {
    cloud.world.workflow("parent", &single("parent", "return ctx.pass({ got: await ctx.child(\"human\", {}) });"));
    cloud.world.workflow("human", &single("human", HUMAN));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("parent", json!({ "title": "t" })).expect("item");
    let item = until(&b.kernel, &id, |item| !item.children.is_empty()).await;
    let child = item.children[0].id.clone();
    until(&b.kernel, &child, WorkItem::waiting_human).await;
    cloud.lapse(&format!("item/{child}"));
    soon(|| (a.kernel.shared.running(&child) != b.kernel.shared.running(&child)).then_some(())).await;
    b.kernel.human_input(&child, "only", "approve", json!({})).expect("answer");
    let item = ended(&b.kernel, &id).await;
    assert!(item.is_finished(), "{:?}", item.ending);
    assert_eq!(item.children.len(), 1);
    assert!(item.children[0].finished);
}

async fn a_rerun_from_another_server_reaches_the_blocked_effect(cloud: &Cloud) {
    cloud.world.provider.then("desk.issue", Reply::Fail(ActionError::reconnect()));
    let body = "const r = await ctx.call(\"desk\", \"issue\", { issue: \"K\" }); return ctx.pass(r);";
    cloud.world.workflow("call", &single("call", body));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("call", json!({ "title": "t" })).expect("item");
    until(&b.kernel, &id, |item| item.impediment.is_some()).await;
    b.kernel.rerun(&id).await.expect("rerun");
    assert!(ended(&b.kernel, &id).await.is_finished());
    assert_eq!(cloud.world.provider.count("desk.issue"), 2);
}

async fn what_an_item_told_before_its_server_died_is_still_followed_up(cloud: &Cloud) {
    cloud.world.workflow("story", &single("story", "return ctx.pass({});"));
    cloud.world.workflow(
        "bundle",
        "import { workflow, on } from \"sdk\";\nexport default workflow({ name: \"bundle\", triggers: [on(\"item.step.finished\", { data: { step: \"only\", state: \"passed\" } }, { title: \"B\" })], async run(ctx) { return await ctx.waitHuman([]); } });",
    );
    let store = cloud.world.store();
    let id = ItemId::from("told");
    let created = WorkflowEvent::ItemCreated {
        id: id.clone(),
        workflow: "story".into(),
        parent: None,
        input: json!({ "title": "t" }),
    };
    let finished = WorkflowEvent::StepFinished {
        step: "only".into(),
        branch: None,
        state: StepState::Passed,
        output: Value::Null,
    };
    let events = [created, finished, WorkflowEvent::Finished { output: Value::Null, delivered: None }];
    let hub = cloud.server("a").await;
    let notices = crate::notices::of(&hub.kernel.shared.config, &id, 0, &events);
    crash(hub.kernel).await;
    assert!(!notices.is_empty());
    let told = store::Appending { events: &events, notices: &notices, link: None };
    store.create(&id, &told).expect("create").expect("created");
    let (a, b) = (cloud.server("b").await, cloud.server("c").await);
    let bundles = || {
        let items = a.kernel.shared.store.items().expect("items");
        items.iter().filter(|item| item.workflow == "bundle").count()
    };
    soon(|| (bundles() == 1).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(bundles(), 1);
    let left = || b.kernel.shared.store.pending_notices().expect("pending").iter().any(|notice| notice.item == "told");
    soon(|| (!left()).then_some(())).await;
    assert_eq!(bundles(), 1);
}

async fn a_server_that_stops_in_order_hands_its_items_over_at_once(cloud: &Cloud) {
    let (log, marker) = exec(cloud, "steady", ", { retry: { max: 3 } }");
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("steady", json!({ "title": "t" })).expect("item");
    soon(|| marker.exists().then_some(())).await;
    a.kernel.stopped().await;
    assert!(a.kernel.shared.idle());
    let live = b.kernel.shared.store.live_claims("item/").expect("claims");
    assert!(!live.contains(&format!("item/{id}")) || b.kernel.shared.running(&id), "the claim was given back");
    assert!(ended(&b.kernel, &id).await.is_finished());
    assert_eq!(std::fs::read_to_string(&log).expect("log"), "runrun");
}

async fn a_server_that_is_leaving_starts_nothing_new_and_finishes_what_it_has(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    let a = cloud.server("a").await;
    let first = a.kernel.create_item("human", json!({ "title": "t" })).expect("item");
    until(&a.kernel, &first, WorkItem::waiting_human).await;
    a.kernel.adopt_no_more();
    let later = a.kernel.create_item("human", json!({ "title": "t" })).expect("item");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!a.kernel.shared.running(&later) && !a.kernel.item(&later).expect("read").expect("item").waiting_human());
    let b = cloud.server("b").await;
    until(&b.kernel, &later, WorkItem::waiting_human).await;
    assert!(b.kernel.shared.running(&later) && a.kernel.shared.running(&first));
    b.kernel.human_input(&first, "only", "approve", json!({})).expect("answer");
    assert!(ended(&a.kernel, &first).await.is_finished());
}

async fn what_another_server_wrote_before_our_own_write_is_still_heard(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    for n in 0..5 {
        let id = a.kernel.create_item("human", json!({ "title": "t" })).expect("item");
        until(&b.kernel, &id, WorkItem::waiting_human).await;
        b.kernel.human_input(&id, "only", "approve", json!({})).expect("answer");
        let named = [WorkflowEvent::Named { title: format!("n{n}") }];
        a.kernel.shared.append(&id, &named).expect("named");
        assert!(ended(&a.kernel, &id).await.is_finished(), "the owner still hears the answer");
    }
}

async fn an_answer_given_while_nobody_runs_the_agent_reaches_the_one_that_adopts_it(cloud: &Cloud) {
    cloud.world.engine.state.ask.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let doomed = cloud.doomed("a");
    let id = doomed.create("agent", json!({ "title": "t" }));
    let asked = soon(|| doomed.server.kernel.asks().first().cloned()).await;
    let logged = |item: &WorkItem| item.effects.values().any(|entry| entry.progress["asks"].is_object());
    let store = cloud.world.store();
    soon(|| store.item(&id).ok().flatten().filter(|item| logged(item))).await;
    let _dead = doomed.die();
    let answering = cloud.server("b").await;
    let given = answering.kernel.answer_ask(&asked.ask.id, &Decision::Approve(domain::PermissionMode::Auto));
    given.expect("answer");
    let item = ended(&answering.kernel, &id).await;
    assert!(item.is_finished());
    let heard = answering.engine.state.answers.lock().expect("answers").clone();
    assert!(heard.iter().all(|(_, decision)| *decision == Decision::Approve(domain::PermissionMode::Auto)), "{heard:?}");
    assert_eq!(heard.len(), 1, "the question asked again got the answer once");
}

async fn turns_of_two_servers_started_together_do_not_all_pass_the_ceiling(cloud: &Cloud) {
    brand::live::load(&["[budget]\nagent_usd = \"0.7\"\n".to_owned()]);
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let mut ids = Vec::new();
    for n in 0..4 {
        let server = if n % 2 == 0 { &a } else { &b };
        ids.push(server.kernel.create_item("agent", json!({ "title": "t" })).expect("item"));
    }
    soon(|| (a.engine.runs() + b.engine.runs() == 2).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(a.engine.runs() + b.engine.runs(), 2, "the rest of the ceiling is held by the two that run");
    for server in [&a, &b] {
        server.engine.state.hold.store(false, Ordering::SeqCst);
        server.engine.state.hold_resumed.store(false, Ordering::SeqCst);
    }
    for id in &ids {
        until(&a.kernel, id, |item| item.is_ended() || item.impediment.is_some()).await;
    }
    let spent = a.kernel.shared.store.spent_since(0, domain::quota::Scope::Agent, "worker").expect("spend");
    assert!((700_000..=800_000).contains(&spent.known_micros), "{spent:?}");
    let reached = ids.iter().filter_map(|id| a.kernel.item(id).ok().flatten()?.impediment?.reason);
    assert!(reached.clone().count() >= 2 && reached.clone().all(|why| why.ends_with("of $0.70")), "{:?}", reached.collect::<Vec<_>>());
    brand::live::load(&[]);
}
