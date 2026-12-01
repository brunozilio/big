use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_engine::checkpoints::Checkpoint;
use agent_engine::sessions::{ANSWERING_ELSEWHERE, Entry, Sessions, records};
use agent_engine::transcript::{Block, Message};
use domain::SessionId;
use domain::trace::{Record, RunInfo};

use super::*;
use crate::db::testing::{Place, on_postgres};

const DATA: &str = "/srv/one";

fn server(place: &Place, data: &str) -> DbSessions {
    DbSessions::on(&Shared::on(place.open(), Path::new(data)))
}

fn brief(place: &Place, stands_for: i64) -> DbSessions {
    let mut shared = Shared::on(place.open(), Path::new(DATA));
    shared.claims = Claims::lasting(shared.db.clone(), stands_for, Duration::from_secs(600));
    DbSessions::on(&shared)
}

fn id() -> SessionId {
    SessionId(uuid::Uuid::new_v4().to_string())
}

fn cwd() -> PathBuf {
    PathBuf::from("/srv/one/worktrees/item-1")
}

fn said(texts: &[&str]) -> Vec<Message> {
    texts.iter().map(|text| Message::user(*text)).collect()
}

fn prompted(text: &str) -> Entry {
    Entry::Prompted { at_ms: 1, prompt: text.to_owned() }
}

fn a_conversation_written_on_one_server_is_read_on_another_whose_folder_is_elsewhere(place: &Place) {
    let (one, two) = (server(place, "/srv/one"), server(place, "/opt/two"));
    let id = id();
    one.record(&cwd(), &id, &prompted("oi")).expect("trace");
    one.save_for(&cwd(), &id, &said(&["a", "b"])).expect("save");
    one.save_for(&cwd(), &id, &said(&["a", "b", "c"])).expect("append");
    let there = Path::new("/opt/two/worktrees/item-1");
    assert_eq!(two.load_for_checked(there, &id), Ok(Some(said(&["a", "b", "c"]))));
    assert_eq!(two.load_for_checked(Path::new("/never/there"), &id), Ok(Some(said(&["a", "b", "c"]))));
    two.save_for(there, &id, &said(&["a"])).expect("rewound elsewhere");
    one.save_for(&cwd(), &id, &said(&["a", "z"])).expect("what the other wrote is seen before appending");
    assert_eq!(two.load_for_checked(there, &id), Ok(Some(said(&["a", "z"]))));
    two.save_compacted(there, &id, &said(&["summary"])).expect("compacted");
    assert_eq!(one.load_for_checked(&cwd(), &id), Ok(Some(said(&["summary"]))));
    assert_eq!(one.load_for_checked(&cwd(), &SessionId("unknown".into())), Ok(None));
    assert_eq!(one.written().rereads, 2, "only when another server wrote or nothing was known");
}

fn the_trace_is_kept_in_order_and_the_stamp_moves_with_every_line(place: &Place) {
    let (one, two) = (server(place, DATA), server(place, DATA));
    let id = id();
    assert_eq!(one.stamp(&cwd(), &id), Ok(None));
    one.save_for(&cwd(), &id, &said(&["before any trace"])).expect("save");
    let first = two.stamp(&cwd(), &id).expect("stamp");
    one.record(&cwd(), &id, &prompted("one")).expect("trace");
    one.flush_trace(&cwd(), &id);
    let second = two.stamp(&cwd(), &id).expect("stamp");
    assert!(second.is_some() && first != second);
    let shown = |store: &DbSessions| -> Vec<Record> { records(store.shown(&cwd(), &id).expect("shown")) };
    assert_eq!(shown(&two).len(), 3, "partial, the replayed prompt and the traced one");
    one.record(&cwd(), &id, &prompted("two")).expect("trace");
    one.save_for(&cwd(), &id, &said(&["before any trace", "more"])).expect("save");
    let again = shown(&two);
    assert_eq!(again.last(), Some(&Record::Prompted { at_ms: 1, prompt: "two".into() }));
    assert_eq!(again, records(two.entries(&cwd(), &id).expect("all")), "read piece by piece or whole, it is the same");
    assert_eq!(shown(&server(place, DATA)), again);
}

fn one_answer_at_a_time_across_servers_and_a_lapsed_holder_writes_nothing(place: &Place) {
    let (one, two) = (brief(place, 400), brief(place, 60_000));
    let id = id();
    one.save_for(&cwd(), &id, &said(&["a"])).expect("save");
    let held = one.hold(&cwd(), &id).expect("held");
    assert_eq!(two.hold(&cwd(), &id).err().as_deref(), Some(ANSWERING_ELSEWHERE));
    assert!(two.save_for(&cwd(), &id, &said(&["a", "stolen"])).is_err(), "nobody writes under another's hold");
    one.save_for(&cwd(), &id, &said(&["a", "b"])).expect("its own");
    std::thread::sleep(Duration::from_millis(600));
    let taken = two.hold(&cwd(), &id).expect("the first one lapsed");
    assert_eq!(two.load_for_checked(&cwd(), &id), Ok(Some(said(&["a", "b"]))));
    assert_eq!(one.save_for(&cwd(), &id, &said(&["a", "b", "late"])), Err(ANSWERING_ELSEWHERE.to_owned()));
    assert!(one.add_checkpoint(&cwd(), &id, Checkpoint::open("late", &[])).is_err());
    two.save_for(&cwd(), &id, &said(&["a", "b", "c"])).expect("the new holder");
    drop(held);
    assert_eq!(one.hold(&cwd(), &id).err().as_deref(), Some(ANSWERING_ELSEWHERE), "the late drop frees nothing");
    drop(taken);
    assert!(one.hold(&cwd(), &id).is_ok_and(|held| held.held()));
    assert_eq!(two.load_for_checked(&cwd(), &id), Ok(Some(said(&["a", "b", "c"]))));
}

fn a_hold_that_is_renewed_outlives_its_term(place: &Place) {
    let mut shared = Shared::on(place.open(), Path::new(DATA));
    shared.claims = Claims::lasting(shared.db.clone(), 800, Duration::from_millis(150));
    let (one, two) = (DbSessions::on(&shared), server(place, DATA));
    let id = id();
    let held = one.hold(&cwd(), &id).expect("held");
    std::thread::sleep(Duration::from_millis(2_000));
    assert!(two.hold(&cwd(), &id).is_err(), "renewed while it runs");
    one.save_for(&cwd(), &id, &said(&["a"])).expect("still its own");
    drop(held);
    assert!(two.hold(&cwd(), &id).is_ok());
}

fn a_hold_of_a_server_that_died_is_taken_when_its_presence_lapses(place: &Place) {
    let shared = Shared::on(place.open(), Path::new(DATA));
    let (one, two) = (DbSessions::on(&shared), server(place, DATA));
    let id = id();
    let held = one.hold(&cwd(), &id).expect("held");
    one.save_for(&cwd(), &id, &said(&["a"])).expect("saved");
    let present = || Claim::serving(shared.db.database(), shared.claims.server(), 1_500).expect("present");
    present();
    let alive = std::sync::atomic::AtomicBool::new(true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while alive.load(Ordering::SeqCst) {
                present();
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let refused = two.hold(&cwd(), &id).map(|_| ());
        assert_eq!(refused, Err(ANSWERING_ELSEWHERE.to_owned()), "a server that stands keeps its conversation");
        alive.store(false, Ordering::SeqCst);
    });
    let since = Instant::now();
    let taken = two.hold(&cwd(), &id).expect("taken");
    assert!(since.elapsed() < Duration::from_secs(10), "long before the claim itself lapses");
    assert!(one.save_for(&cwd(), &id, &said(&["a", "late"])).is_err(), "what is left of the other is refused");
    drop((taken, held));
}

fn a_hold_another_server_took_or_that_lapsed_is_told_once(place: &Place) {
    let mut shared = Shared::on(place.open(), Path::new(DATA));
    shared.claims = Claims::lasting(shared.db.clone(), 2_000, Duration::from_millis(100));
    let one = DbSessions::on(&shared);
    let id = id();
    let held = one.hold(&cwd(), &id).expect("held");
    let told = Arc::new(AtomicU64::new(0));
    held.when_lost(&|| {
        let told = Arc::clone(&told);
        Box::new(move || {
            told.fetch_add(1, Ordering::SeqCst);
        })
    });
    assert_eq!(shared.claims.count(SESSION), 1);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(told.load(Ordering::SeqCst), 0, "it stands while it is renewed");
    let taken = "UPDATE claims SET holder = 'other', epoch = epoch + 1 WHERE SUBSTR(name, 1, 8) = 'session:'";
    shared.db.write(|conn| conn.execute(taken, &[])).expect("taken");
    let give_up = Instant::now() + Duration::from_secs(5);
    while told.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < give_up, "the loss is never told");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(told.load(Ordering::SeqCst), 1);
    drop(held);
    assert_eq!(shared.claims.count(SESSION), 0);
}

fn a_hold_that_cannot_be_renewed_is_told_before_it_lapses(place: &Place) {
    let mut shared = Shared::on(place.open(), Path::new(DATA));
    shared.claims = Claims::lasting(shared.db.clone(), 3_000, Duration::from_secs(600));
    let (one, two) = (DbSessions::on(&shared), server(place, DATA));
    let id = id();
    let held = one.hold(&cwd(), &id).expect("held");
    let told = Arc::new(std::sync::atomic::AtomicBool::new(false));
    held.when_lost(&|| {
        let told = Arc::clone(&told);
        Box::new(move || told.store(true, Ordering::SeqCst))
    });
    let give_up = Instant::now() + Duration::from_secs(10);
    while !told.load(Ordering::SeqCst) {
        assert!(two.hold(&cwd(), &id).is_err(), "nobody takes it before it is told");
        assert!(Instant::now() < give_up, "the loss is never told");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn a_new_session_is_held_from_its_first_run(place: &Place) {
    let (one, two) = (server(place, DATA), server(place, DATA));
    let id = id();
    let held = one.hold_new(&cwd(), &id).expect("held");
    assert!(two.hold(&cwd(), &id).is_err());
    one.save_for(&cwd(), &id, &said(&["a"])).expect("save");
    drop(held);
    assert!(two.hold(&cwd(), &id).is_ok());
}

fn two_servers_asking_at_once_get_one_hold(place: &Place) {
    let servers: Vec<DbSessions> = (0..4).map(|_| server(place, DATA)).collect();
    let id = id();
    let won = std::thread::scope(|scope| {
        let asks: Vec<_> = servers.iter().map(|one| scope.spawn(|| one.hold(&cwd(), &id))).collect();
        let holds: Vec<_> = asks.into_iter().map(|ask| ask.join().expect("asked")).collect();
        holds.iter().filter(|hold| hold.is_ok()).count()
    });
    assert_eq!(won, 1);
}

fn appends_from_two_servers_never_share_a_number_nor_lose_a_line(place: &Place) {
    let servers = [server(place, DATA), server(place, DATA)];
    let id = id();
    std::thread::scope(|scope| {
        for (at, one) in servers.iter().enumerate() {
            let id = &id;
            scope.spawn(move || {
                for line in 0..15 {
                    one.record(&cwd(), id, &prompted(&format!("{at}-{line}"))).expect("trace");
                    one.flush_trace(&cwd(), id);
                }
            });
        }
    });
    let entries = servers[0].entries(&cwd(), &id).expect("all");
    assert_eq!(entries.len(), 30);
    for at in 0..2 {
        let own: Vec<&Entry> = entries
            .iter()
            .filter(|entry| matches!(entry, Entry::Prompted { prompt, .. } if prompt.starts_with(&format!("{at}-"))))
            .collect();
        let wanted: Vec<Entry> = (0..15).map(|line| prompted(&format!("{at}-{line}"))).collect();
        assert_eq!(own, wanted.iter().collect::<Vec<_>>());
    }
}

fn a_write_that_dies_half_way_leaves_nothing(place: &Place) {
    let one = server(place, DATA);
    let id = id();
    one.save_for(&cwd(), &id, &said(&["a"])).expect("save");
    let named = one.named(&cwd(), &id).expect("named");
    let before = one.stamp(&cwd(), &id).expect("stamp");
    one.record(&cwd(), &id, &prompted("kept for later")).expect("trace");
    let died = one.appended(&named, |conn, head| {
        let lines = [Line::of(&Entry::Message(Message::user("half"))).expect("line")];
        rows::append(conn, &named.session, head, &lines)?;
        Err(database::Error::decode("the connection went away"))
    });
    assert!(died.is_err());
    let other = server(place, DATA);
    assert_eq!(other.load_for_checked(&cwd(), &id), Ok(Some(said(&["a"]))));
    assert_eq!(other.stamp(&cwd(), &id), Ok(before), "nothing of it stayed");
    one.save_for(&cwd(), &id, &said(&["a", "b"])).expect("goes on");
    assert_eq!(other.load_for_checked(&cwd(), &id), Ok(Some(said(&["a", "b"]))));
    let entries = other.entries(&cwd(), &id).expect("all");
    assert!(entries.contains(&prompted("kept for later")), "the trace that waited is written with the next line");
}

fn a_connection_killed_in_the_middle_of_a_write_leaves_nothing_and_the_next_one_goes_on(place: &Place) {
    let (one, two) = (server(place, DATA), server(place, DATA));
    let id = id();
    let held = one.hold(&cwd(), &id).expect("held");
    one.save_for(&cwd(), &id, &said(&["a"])).expect("save");
    let named = one.named(&cwd(), &id).expect("named");
    let died = one.appended(&named, |conn, head| {
        let lines = [Line::of(&Entry::Message(Message::user("half"))).expect("line")];
        rows::append(conn, &named.session, head, &lines)?;
        conn.batch("SELECT pg_terminate_backend(pg_backend_pid())")?;
        Ok(Vec::new())
    });
    assert!(died.is_err());
    assert_eq!(two.load_for_checked(&cwd(), &id), Ok(Some(said(&["a"]))));
    one.save_for(&cwd(), &id, &said(&["a", "b"])).expect("on a new connection");
    assert_eq!(two.load_for_checked(&cwd(), &id), Ok(Some(said(&["a", "b"]))));
    drop(held);
}

on_postgres!(
    connection_killed_on_postgres => a_connection_killed_in_the_middle_of_a_write_leaves_nothing_and_the_next_one_goes_on,
);

fn checkpoints_keep_the_files_once_and_follow_the_folder(place: &Place) {
    let (one, two) = (server(place, "/srv/one"), server(place, "/opt/two"));
    let id = id();
    let content = agent_engine::checkpoints::packed(b"before \0 binary");
    let mut checkpoint = Checkpoint::open("first", &[]);
    checkpoint.files.insert(cwd().join("src/a.rs"), Some(content.clone()));
    checkpoint.files.insert(cwd().join("src/b.rs"), Some(content.clone()));
    checkpoint.files.insert(cwd().join("new.rs"), None);
    one.add_checkpoint(&cwd(), &id, checkpoint.clone()).expect("added");
    one.add_checkpoint(&cwd(), &id, checkpoint.clone()).expect("the same turn again");
    assert_eq!(one.checkpoint_count(&cwd(), &id), Ok(1));
    let bodies = "SELECT COUNT(*) FROM session_contents";
    assert_eq!(one.db.read(|conn| conn.one::<i64>(bodies, &[])).ok().flatten(), Some(1));
    assert_eq!(two.load_checkpoints(&cwd(), &id), Ok(vec![checkpoint.clone()]));
    let moved = two.load_checkpoints(Path::new("/elsewhere/tree"), &id).expect("moved");
    assert_eq!(moved[0].files.get(Path::new("/elsewhere/tree/src/a.rs")), Some(&Some(content)));
    for turn in 0..(agent_engine::checkpoints::KEPT_AT_MOST + 2) {
        let mut next = Checkpoint::open(&format!("turn {turn}"), &said(&["x"]));
        next.files.insert(cwd().join("a"), Some(agent_engine::checkpoints::packed(turn.to_string().as_bytes())));
        two.add_checkpoint(&cwd(), &id, next).expect("added");
    }
    let all = one.load_checkpoints(&cwd(), &id).expect("all");
    assert_eq!(all.len(), agent_engine::checkpoints::KEPT_AT_MOST + 3);
    assert!(all[0].files_dropped && all[0].files.is_empty() && !all[3].files_dropped);
    let kept = i64::try_from(agent_engine::checkpoints::KEPT_AT_MOST).unwrap_or(0);
    assert_eq!(one.db.read(|conn| conn.one::<i64>(bodies, &[])).ok().flatten(), Some(kept));
    one.save_checkpoints(&cwd(), &id, &all[..1]).expect("rewound");
    assert_eq!(two.checkpoint_count(&cwd(), &id), Ok(1));
    assert_eq!(one.db.read(|conn| conn.one::<i64>(bodies, &[])).ok().flatten(), Some(0));
}

fn worktrees_and_snapshots_are_shared(place: &Place) {
    let (one, two) = (server(place, "/srv/one"), server(place, "/opt/two"));
    let id = id();
    let state = agent_engine::agent_runtime::WorktreeState {
        cwd: "/srv/one/repo/wt".into(),
        root: "/srv/one/repo".into(),
        base_commit: "abc".into(),
    };
    one.save_worktree(&cwd(), &id, &state).expect("saved");
    let there = two.load_worktree(&cwd(), &id).expect("read").expect("kept");
    assert_eq!((there.cwd, there.root), ("/opt/two/repo/wt".into(), "/opt/two/repo".into()));
    two.forget_worktree(&cwd(), &id).expect("forgotten");
    assert_eq!(one.load_worktree(&cwd(), &id), Ok(None));
    assert!(one.load_snapshot(&cwd(), &id).is_none());
    let snapshot = agent_engine::prompt::Snapshot {
        date: "2026".into(),
        time_zone: String::new(),
        git: None,
        top_level: Default::default(),
    };
    one.save_snapshot(&cwd(), &id, &snapshot).expect("saved");
    assert!(two.load_snapshot(&cwd(), &id).is_some_and(|kept| kept.date == "2026"));
}

fn a_long_conversation_is_read_in_pages_and_from_its_last_restart(place: &Place) {
    let one = server(place, DATA);
    let id = id();
    let long: Vec<Message> = (0..450).map(|at| Message::user(format!("m{at}"))).collect();
    one.save_for(&cwd(), &id, &long).expect("long");
    let fresh = server(place, DATA);
    assert_eq!(fresh.load_for_checked(&cwd(), &id).map(|kept| kept.map(|all| all.len())), Ok(Some(450)));
    let blocks = vec![Block::Text("NUL \u{0} and é".into())];
    fresh.save_compacted(&cwd(), &id, &[Message::assistant(blocks.clone())]).expect("compacted");
    assert_eq!(one.load_for_checked(&cwd(), &id), Ok(Some(vec![Message::assistant(blocks)])));
}

fn the_owner_is_the_one_of_the_first_run(place: &Place) {
    let one = server(place, DATA);
    let id = id();
    for owner in ["ana", "bia"] {
        let run = RunInfo { owner: Some(owner.into()), application: Some("app-1".into()), ..RunInfo::default() };
        one.record(&cwd(), &id, &Entry::Opened { at_ms: 1, run }).expect("opened");
        one.flush_trace(&cwd(), &id);
    }
    let owner = one.db.read(|conn| conn.one::<String>("SELECT owner || '/' || application FROM session_logs", &[]));
    assert_eq!(owner.ok().flatten().as_deref(), Some("ana/app-1"));
}

macro_rules! on_both {
    ($($sqlite:ident, $postgres:ident => $scenario:path),* $(,)?) => {
        $(#[test]
        fn $sqlite() {
            $scenario(&Place::file());
        })*
        on_postgres!($($postgres => $scenario),*);
    };
}

on_both!(
    read_elsewhere, read_elsewhere_on_postgres => a_conversation_written_on_one_server_is_read_on_another_whose_folder_is_elsewhere,
    trace_order, trace_order_on_postgres => the_trace_is_kept_in_order_and_the_stamp_moves_with_every_line,
    fencing, fencing_on_postgres => one_answer_at_a_time_across_servers_and_a_lapsed_holder_writes_nothing,
    renewed, renewed_on_postgres => a_hold_that_is_renewed_outlives_its_term,
    loss_told, loss_told_on_postgres => a_hold_another_server_took_or_that_lapsed_is_told_once,
    died, died_on_postgres => a_hold_of_a_server_that_died_is_taken_when_its_presence_lapses,
    lapse_told, lapse_told_on_postgres => a_hold_that_cannot_be_renewed_is_told_before_it_lapses,
    held_from_the_first_run, held_from_the_first_run_on_postgres => a_new_session_is_held_from_its_first_run,
    double_hold, double_hold_on_postgres => two_servers_asking_at_once_get_one_hold,
    concurrent_appends, concurrent_appends_on_postgres => appends_from_two_servers_never_share_a_number_nor_lose_a_line,
    killed_mid_append, killed_mid_append_on_postgres => a_write_that_dies_half_way_leaves_nothing,
    checkpoints_shared, checkpoints_shared_on_postgres => checkpoints_keep_the_files_once_and_follow_the_folder,
    worktrees, worktrees_on_postgres => worktrees_and_snapshots_are_shared,
    long_conversation, long_conversation_on_postgres => a_long_conversation_is_read_in_pages_and_from_its_last_restart,
    first_owner, first_owner_on_postgres => the_owner_is_the_one_of_the_first_run,
);
