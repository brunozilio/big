use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_engine::checkpoints::Checkpoint;
use agent_engine::sessions::{Entry, FileSessions, Sessions, scoped_id};
use agent_engine::tools::kept::{AgentFolders, Boards};
use agent_engine::transcript::Message;
use domain::task_board::Board;
use domain::{EngineEvent, SessionId};

use super::*;
use crate::db::testing::{Place, on_postgres};
use crate::shared::boards::DbBoards;
use crate::shared::folders::DbFolders;

const KEY: [u8; 32] = [7; 32];
const KEYED: domain::ModelProvider = domain::ModelProvider::new("keyed");

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn root(&self) -> DataRoot {
        DataRoot::under(self.data())
    }

    fn shared(&self, place: &Place) -> LocalServices {
        let mut services = LocalServices::on_database(self.root(), place.database(), KEY);
        services.homes = Arc::new(crate::OwnerHome::at(self.home()));
        services
    }

    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![self.dir.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("listed").flatten() {
                match entry.path() {
                    path if path.is_dir() => folders.push(path),
                    path => found.push((path.clone(), std::fs::read(path).expect("read"))),
                }
            }
        }
        found.sort();
        found
    }
}

fn said(texts: &[&str]) -> Vec<Message> {
    texts.iter().map(|text| Message::user(*text)).collect()
}

fn work() -> &'static Path {
    Path::new("/never-there/work")
}

fn remember(services: &LocalServices, text: &str) {
    let edit = domain::MemoryEdit::Remember {
        kind: domain::MemoryKind::Semantic,
        text: text.to_owned(),
        tags: Vec::new(),
        touches: Vec::new(),
        scope: Default::default(),
    };
    let by = domain::Provenance { author: domain::Author::User, now: 5, origin: None, lineage: None, owner: None };
    crate::features::memory::of(services).edit(work(), &[edit], by).expect("memory");
}

fn memories(services: &LocalServices) -> Vec<String> {
    crate::features::memory::of(services).load(work()).memories.into_iter().map(|memory| memory.text).collect()
}

fn a_machine_in_use() -> Machine {
    llm_providers::testing::install();
    let machine = Machine { dir: tempfile::tempdir().expect("dir") };
    let engine = Arc::new(agent_engine::fake::FakeEngine::new(Vec::new(), Vec::new()));
    let local = LocalServices::with_engine(engine).kept_in(&machine.data());
    local.catalog.update(&mut |catalog| catalog.started(&SessionId("listed".into()), work(), 9));
    local.providers.connect(KEYED, "sk-proj-0123456789abcd");
    local.settings.save(&serde_json::json!({"model": "m"})).expect("settings");
    remember(&local, "uses wgpu");
    let store = FileSessions::new(machine.root().sessions());
    let listed = SessionId("listed".into());
    store.record(work(), &listed, &Entry::Prompted { at_ms: 1, prompt: "oi".into() }).expect("trace");
    store.save_for(work(), &listed, &said(&["a", "b"])).expect("saved");
    store.save_for(work(), &listed, &said(&["a", "c"])).expect("amended");
    let mut checkpoint = Checkpoint::open("a", &[]);
    checkpoint.files.insert(work().join("x"), Some(agent_engine::checkpoints::packed(b"was")));
    store.add_checkpoint(work(), &listed, checkpoint).expect("checkpoint");
    let alone = SessionId("told-by-its-trace".into());
    let started = Entry::Event { at_ms: 1, event: EngineEvent::SessionStarted(alone.clone()) };
    store.record(Path::new("/other"), &alone, &started).expect("trace");
    store.save_for(Path::new("/other"), &alone, &said(&["alone"])).expect("saved");
    store.save_for(Path::new("/lost"), &SessionId("nobody-knows".into()), &said(&["lost"])).expect("saved");
    let older = scoped_id(Path::new("/older"), &SessionId("older".into())).0;
    let text = serde_json::to_string(&said(&["before the log"])).expect("json");
    std::fs::write(machine.root().sessions().join(format!("{older}.json")), text).expect("older");
    local.catalog.update(&mut |catalog| catalog.started(&SessionId("older".into()), Path::new("/older"), 3));
    let own = machine.home().join(brand::DIR);
    let mut board = Board::default();
    board.create("Build", "", None).expect("task");
    std::fs::create_dir_all(own.join("tasks/listed")).expect("tasks");
    std::fs::write(own.join("tasks/listed/tasks.json"), serde_json::to_string(&board).expect("json")).expect("board");
    let agent = own.join("agent-memory/owner").join(agent_engine::agent_runtime::agent_key("reviewer"));
    std::fs::create_dir_all(&agent).expect("agent");
    std::fs::write(agent.join("MEMORY.md"), "learned\n").expect("memory");
    machine
}

fn everything_kept_on_a_machine_is_brought_once_and_stays_there(place: &Place) {
    let machine = a_machine_in_use();
    let services = machine.shared(place);
    assert!(services.kept_on_this_machine());
    let before: Vec<_> = machine.files().into_iter().filter(|(path, _)| !path.ends_with("app.db")).collect();
    services.import_local(&|session| (session == "listed").then(|| "ana".to_owned())).expect("imported");

    let listed: Vec<String> = services.catalog.read().listed().iter().map(|one| one.session.0.clone()).collect();
    assert_eq!(listed, ["listed", "older"], "the session list came before the tables existed");
    assert_eq!(memories(&services), ["uses wgpu"]);
    assert_eq!(services.settings.load(), Some(serde_json::json!({"model": "m"})));
    let key = services.providers.key(KEYED).expect("the account and its key");
    assert!(key.secret().contains("sk-proj-0123456789abcd"));
    let of = |cwd: &str, id: &str| services.sessions.load_for_checked(Path::new(cwd), &SessionId(id.into()));
    assert_eq!(of("/never-there/work", "listed"), Ok(Some(said(&["a", "c"]))));
    assert_eq!(of("/other", "told-by-its-trace"), Ok(Some(said(&["alone"]))));
    assert_eq!(of("/lost", "nobody-knows"), Ok(Some(said(&["lost"]))), "found by the name its file had");
    assert_eq!(of("/older", "older"), Ok(Some(said(&["before the log"]))));
    let checkpoints = services.sessions.load_checkpoints(work(), &SessionId("listed".into())).expect("checkpoints");
    assert_eq!(checkpoints[0].files.get(&work().join("x")), Some(&Some(agent_engine::checkpoints::packed(b"was"))));
    let shared = services.shared.clone().expect("shared");
    let owner = "SELECT owner FROM session_logs WHERE session = 'listed'";
    assert_eq!(shared.db.read(|conn| conn.one::<String>(owner, &[])).ok().flatten().as_deref(), Some("ana"));
    let mut tasks = 0;
    DbBoards::on(&shared)
        .change("listed", &mut |board| {
            tasks = board.listed().len();
            Ok(())
        })
        .expect("board");
    assert_eq!(tasks, 1);
    let key = agent_engine::agent_runtime::agent_key("reviewer");
    let folder = DbFolders::on(&shared).open(domain::principal::LOCAL_USER, &key).expect("folder");
    assert_eq!(std::fs::read_to_string(folder.dir().join("MEMORY.md")).expect("memory"), "learned\n");

    let after = machine.files();
    for (path, bytes) in &before {
        assert!(after.iter().any(|(kept, now)| kept == path && now == bytes), "{} stays", path.display());
    }
    services.sessions.save_for(work(), &SessionId("listed".into()), &said(&["a", "c", "d"])).expect("goes on");
    services.providers.disconnect(KEYED);
    services.import_local(&|_| None).expect("again");
    assert_eq!(of("/never-there/work", "listed"), Ok(Some(said(&["a", "c", "d"]))), "nothing is brought twice");
    assert!(services.providers.key(KEYED).is_err(), "what was removed does not come back");
}

fn an_import_that_stops_goes_on_where_it_was(place: &Place) {
    let machine = a_machine_in_use();
    let services = machine.shared(place);
    let shared = services.shared.clone().expect("shared");
    let hide = |sql: &str| shared.db.write(|conn| conn.batch(sql)).expect("schema");
    hide("ALTER TABLE session_entries RENAME TO hidden");
    assert!(services.import_local(&|_| None).is_err());
    let marked = "SELECT COUNT(*) FROM imported_files WHERE name LIKE 'session/%'";
    assert_eq!(shared.db.read(|conn| conn.one::<i64>(marked, &[])).ok().flatten(), Some(0));
    let logs = "SELECT COUNT(*) FROM session_logs";
    assert_eq!(shared.db.read(|conn| conn.one::<i64>(logs, &[])).ok().flatten(), Some(0), "no half conversation");
    hide("ALTER TABLE hidden RENAME TO session_entries");
    services.import_local(&|_| None).expect("goes on");
    assert_eq!(shared.db.read(|conn| conn.one::<i64>(marked, &[])).ok().flatten(), Some(4));
    let kept = services.sessions.load_for_checked(work(), &SessionId("listed".into()));
    assert_eq!(kept, Ok(Some(said(&["a", "c"]))));
}

fn two_servers_bring_it_once(place: &Place) {
    let machine = a_machine_in_use();
    let servers = [machine.shared(place), machine.shared(place)];
    std::thread::scope(|scope| {
        for services in &servers {
            scope.spawn(|| services.import_local(&|_| None).expect("imported"));
        }
    });
    assert_eq!(memories(&servers[0]), ["uses wgpu"]);
    let kept = servers[1].sessions.load_for_checked(work(), &SessionId("listed".into()));
    assert_eq!(kept, Ok(Some(said(&["a", "c"]))));
}

fn with_a_shared_database_nothing_is_written_on_the_disk(place: &Place) {
    llm_providers::testing::install();
    let machine = Machine { dir: tempfile::tempdir().expect("dir") };
    std::fs::create_dir_all(machine.data()).expect("data");
    std::fs::create_dir_all(machine.home()).expect("home");
    let services = machine.shared(place);
    let (id, cwd) = (SessionId("s".into()), machine.data().join("worktrees/item"));
    let held = services.sessions.hold_new(&cwd, &id).expect("held");
    services.sessions.record(&cwd, &id, &Entry::Prompted { at_ms: 1, prompt: "oi".into() }).expect("trace");
    services.sessions.save_for(&cwd, &id, &said(&["a"])).expect("saved");
    services.sessions.add_checkpoint(&cwd, &id, Checkpoint::open("a", &[])).expect("checkpoint");
    services.sessions.end_trace(&cwd, &id);
    drop(held);
    services.catalog.update(&mut |catalog| catalog.started(&id, &cwd, 9));
    services.providers.connect(KEYED, "sk-proj-0123456789abcd");
    services.settings.save(&serde_json::json!({"model": "m"})).expect("settings");
    remember(&services, "uses wgpu");
    let secret = domain::SecretId::new();
    services.secrets.set(secret, &crate::Secrets::from([("k".into(), "v".into())])).expect("secret");
    drop(services.secrets.hold_for_refresh(secret).expect("held"));
    let shared = services.shared.clone().expect("shared");
    DbBoards::on(&shared).change("s", &mut |board| board.create("x", "", None).map(drop)).expect("board");
    let folder = DbFolders::on(&shared).open("ana", "reviewer").expect("folder");
    std::fs::write(folder.dir().join("MEMORY.md"), "x").expect("memory");
    drop(folder);
    assert!(services.providers.key(KEYED).is_ok());
    services.import_local(&|_| None).expect("nothing to bring");
    assert_eq!(machine.files(), Vec::new());
    assert_eq!(std::fs::read_dir(machine.data()).expect("data").count(), 0, "not even a folder");
}

on_postgres!(
    brought_once_on_postgres => everything_kept_on_a_machine_is_brought_once_and_stays_there,
    resumed_on_postgres => an_import_that_stops_goes_on_where_it_was,
    together_on_postgres => two_servers_bring_it_once,
    nothing_on_disk_on_postgres => with_a_shared_database_nothing_is_written_on_the_disk,
);
