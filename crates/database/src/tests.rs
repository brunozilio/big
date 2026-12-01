use super::*;

#[test]
fn placeholders_become_numbered_for_postgres_outside_quotes() {
    assert_eq!(
        for_postgres("SELECT a FROM t WHERE b = ?1 AND c = ?2 OR d = ?1"),
        "SELECT a FROM t WHERE b = $1 AND c = $2 OR d = $1"
    );
    assert_eq!(for_postgres("INSERT INTO t VALUES (?, ?)"), "INSERT INTO t VALUES ($1, $2)");
    assert_eq!(for_postgres("SELECT '?1' FROM t WHERE a = ?1"), "SELECT '?1' FROM t WHERE a = $1");
}

#[test]
fn the_schema_uses_postgres_types() {
    let made = schema_for_postgres(
        "CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL, b BLOB, r REAL, integers_seen INTEGER) WITHOUT ROWID;",
    );
    assert_eq!(
        made,
        "CREATE TABLE t (id TEXT PRIMARY KEY, n BIGINT NOT NULL, b BYTEA, r DOUBLE PRECISION, integers_seen BIGINT) ;"
    );
}

fn upgraded(db: &Database) {
    let added = ["CREATE TABLE u (id TEXT PRIMARY KEY)", "ALTER TABLE u ADD COLUMN more TEXT"];
    let (old, new) = (Steps::strict(&added[..1]), Steps { all: &added, readable_from: 1 });
    assert!(new.declared_right());
    assert_eq!(db.migrate_steps("upgrades", old).ok(), Some(0));
    assert_eq!(db.migrate_steps("upgrades", new).ok(), Some(1));
    assert_eq!(db.migrate_steps("upgrades", old).ok(), Some(2), "an older one starts again: what came only adds");
    assert_eq!(db.migrate_steps("upgrades", new).ok(), Some(2));
    assert!(db.migrate_steps("upgrades", Steps::strict(&[])).is_err(), "one that does not know the first step does not");
    let broken = [added[0], added[1], "ALTER TABLE u DROP COLUMN more"];
    let breaking = Steps { all: &broken, readable_from: 2 };
    assert!(!breaking.declared_right());
    assert_eq!(db.migrate_steps("upgrades", Steps::strict(&broken)).ok(), Some(2));
    assert!(db.migrate_steps("upgrades", new).is_err(), "nor one from before a step that takes something away");
}

#[test]
fn a_step_that_only_adds_leaves_an_older_server_able_to_start_and_another_does_not() {
    upgraded(&Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!()));
    for step in ["CREATE TABLE a (b TEXT); CREATE INDEX c ON a (b);", "ALTER TABLE a ADD COLUMN d TEXT NOT NULL DEFAULT ''"] {
        assert!(steps::only_adds(step), "{step}");
    }
    for step in ["CREATE UNIQUE INDEX c ON a (b)", "ALTER TABLE a ADD COLUMN d TEXT NOT NULL", "UPDATE a SET b = 1", "ALTER TABLE a RENAME TO b", "DROP TABLE a"] {
        assert!(!steps::only_adds(step), "{step}");
    }
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_step_that_only_adds_leaves_an_older_server_able_to_start_on_postgres() {
    let Some((_, db)) = on_schema("steps") else { return };
    upgraded(&db);
}

fn exercised(db: &Database) {
    let steps = ["CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL, b BLOB, r REAL)"];
    assert_eq!(db.migrate("schema_steps", &steps).ok(), Some(0));
    assert_eq!(db.migrate("schema_steps", &steps).ok(), Some(1));
    let wrote = db.write(|conn| {
        conn.execute("INSERT INTO t (id, n, b, r) VALUES (?1, ?2, ?3, ?4)", args!["a", 3_i64, vec![1_u8, 2], 1.5_f64])?;
        conn.execute("INSERT INTO t (id, n, b) VALUES (?1, ?2, ?3)", args!["b", 4_i64, Option::<Vec<u8>>::None])
    });
    assert_eq!(wrote.ok(), Some(1));
    let read = db.read(|conn| conn.all::<String>("SELECT id FROM t ORDER BY n DESC", &[]));
    assert_eq!(read.ok(), Some(vec!["b".to_owned(), "a".to_owned()]));
    let row = db.read(|conn| conn.row("SELECT n, b, r FROM t WHERE id = ?1", args!["a"])).ok().flatten();
    let got = row.map(|row| (row.get::<i64>(0).ok(), row.get::<Vec<u8>>(1).ok(), row.get::<f64>(2).ok()));
    assert_eq!(got, Some((Some(3), Some(vec![1, 2]), Some(1.5))));
    let nothing =
        db.read(|conn| conn.one::<Option<Vec<u8>>>("SELECT b FROM t WHERE id = ?1", args!["b"])).ok().flatten();
    assert_eq!(nothing, Some(None));
    let failed = db.write(|conn| {
        conn.execute("INSERT INTO t (id, n) VALUES (?1, ?2)", args!["c", 5_i64])?;
        conn.execute("INSERT INTO t (id, n) VALUES (?1, ?2)", args!["a", 6_i64])
    });
    assert!(failed.as_ref().is_err_and(Error::conflict));
    assert_eq!(db.read(|conn| conn.one::<i64>("SELECT COUNT(*) FROM t", &[])).ok().flatten(), Some(2));
    let upserted = db.write(|conn| {
        conn.execute(
            "INSERT INTO t (id, n) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET n = excluded.n",
            args!["a", 9_i64],
        )?;
        conn.execute("INSERT INTO t (id, n) VALUES (?1, ?2) ON CONFLICT DO NOTHING", args!["a", 10_i64])
    });
    assert_eq!(upserted.ok(), Some(0));
    assert_eq!(db.read(|conn| conn.one::<i64>("SELECT n FROM t WHERE id = ?1", args!["a"])).ok().flatten(), Some(9));
    let flag = db.read(|conn| conn.one::<bool>("SELECT n > ?1 FROM t WHERE id = 'a'", args![1_i64])).ok().flatten();
    assert_eq!(flag, Some(true));
    assert!(db.migrate("schema_steps", &[]).is_err());
}

#[test]
fn sqlite_reads_writes_migrates_and_refuses_a_newer_schema() {
    exercised(&Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!()));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn postgres_behaves_like_sqlite() {
    let Ok(url) = std::env::var("DATABASE_TEST_URL") else { return };
    let db = Database::postgres(&Target { url, ca_file: String::new() }).unwrap_or_else(|error| panic!("{error}"));
    db.write(|conn| conn.batch("DROP TABLE IF EXISTS t; DROP TABLE IF EXISTS schema_steps;"))
        .unwrap_or_else(|error| panic!("{error}"));
    exercised(&db);
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_sqlite_database_is_copied_once_into_postgres_parents_first() {
    let Ok(url) = std::env::var("DATABASE_TEST_URL") else { return };
    let target = Database::postgres(&Target { url, ca_file: String::new() }).unwrap_or_else(|error| panic!("{error}"));
    let reset = "DROP TABLE IF EXISTS child; DROP TABLE IF EXISTS parent; DROP TABLE IF EXISTS steps; DROP TABLE IF EXISTS copied_from_sqlite;";
    target.write(|conn| conn.batch(reset)).unwrap_or_else(|error| panic!("{error}"));
    let schema = [
        "CREATE TABLE child (id TEXT PRIMARY KEY, parent TEXT NOT NULL REFERENCES parent (id), n INTEGER) WITHOUT ROWID",
        "CREATE TABLE parent (id TEXT PRIMARY KEY, body BLOB)",
    ];
    let ordered = [schema[1], schema[0]];
    let source = Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!());
    source.migrate("steps", &ordered).unwrap_or_else(|error| panic!("{error}"));
    target.migrate("steps", &ordered).unwrap_or_else(|error| panic!("{error}"));
    source
        .write(|conn| {
            conn.execute("INSERT INTO parent (id, body) VALUES (?1, ?2)", args!["p", vec![7_u8]])?;
            conn.execute("INSERT INTO child (id, parent, n) VALUES (?1, ?2, ?3)", args!["c", "p", 3_i64])
        })
        .unwrap_or_else(|error| panic!("{error}"));
    let first = copy_into(&source, &target, &[]).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(first, Some(Copied { tables: 2, rows: 2 }));
    assert_eq!(copy_into(&source, &target, &[]).ok(), Some(None));
    let n = target.read(|conn| conn.one::<i64>("SELECT n FROM child WHERE parent = ?1", args!["p"])).ok().flatten();
    assert_eq!(n, Some(3));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn the_password_is_asked_on_every_new_connection() {
    let Ok(url) = std::env::var("DATABASE_TEST_URL") else { return };
    let bare = url.replace(":test@", "@");
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&asked);
    let password: Password = std::sync::Arc::new(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("test".to_owned())
    });
    let db = Database::postgres_with_password(&Target { url: bare, ca_file: String::new() }, password)
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(db.read(|conn| conn.one::<i64>("SELECT 1::BIGINT", &[])).ok().flatten(), Some(1));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

fn claimed(db: &Database) {
    let first = Claim::take(db, "item/a", "one", 60_000).unwrap_or_else(|error| panic!("{error}"));
    let first = first.unwrap_or_else(|| panic!("the claim is free"));
    assert_eq!(first.epoch, 1);
    assert_eq!(Claim::take(db, "item/a", "two", 60_000).ok(), Some(None));
    assert_eq!(Claim::take(db, "item/a", "one", 60_000).ok().flatten().map(|claim| claim.epoch), Some(1));
    assert_eq!(first.renew(db, 60_000).ok(), Some(true));
    assert_eq!(db.write(|conn| first.stands(conn)).ok(), Some(true));
    assert!(first.release(db).is_ok());
    assert_eq!(first.renew(db, 60_000).ok(), Some(false));
    let second = Claim::take(db, "item/a", "two", 1).ok().flatten().unwrap_or_else(|| panic!("it was released"));
    assert_eq!(second.epoch, 2);
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(second.renew(db, 60_000).ok(), Some(false), "a lapsed claim is not renewed");
    let third = Claim::take(db, "item/a", "two", 60_000).ok().flatten().unwrap_or_else(|| panic!("it lapsed"));
    assert_eq!(third.epoch, 3, "taking it again after a lapse is another epoch");
    assert_eq!(db.write(|conn| second.stands(conn)).ok(), Some(false));
    let held = Claim::held(db, "item/").unwrap_or_default();
    assert_eq!(held, [Held { name: "item/a".into(), holder: "two".into(), epoch: 3, live: true }]);
    assert!(third.release(db).is_ok());
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(Claim::forget(db, "item/", 0).ok(), Some(1));
}

fn left_behind(db: &Database) {
    let taken = |server: &str| Claim::take(db, "session:a", &format!("{server}.run"), 60_000).ok().flatten();
    let first = taken("one").unwrap_or_else(|| panic!("free"));
    let behind = || db.write(|conn| Claim::behind(conn, "session:a")).unwrap_or_else(|error| panic!("{error}"));
    let holder = || db.write(|conn| Claim::holder_of(conn, "session:a")).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(behind(), Behind::Unknown, "a holder that never said it serves keeps its claim");
    assert!(Claim::serving(db, "one", 100).is_ok_and(|claim| claim.is_some()));
    assert!(matches!(behind(), Behind::Serving(_)));
    assert_eq!((taken("two"), holder()), (None, Some("one.run".to_owned())));
    std::thread::sleep(std::time::Duration::from_millis(130));
    assert_eq!(holder(), None, "nobody answers for a server that is gone");
    assert_eq!(behind(), Behind::Freed);
    assert_eq!(db.write(|conn| first.stands(conn)).ok(), Some(false));
    assert_eq!(taken("two").map(|claim| claim.epoch), Some(2));
}

#[test]
fn what_a_server_that_is_gone_held_is_free() {
    left_behind(&Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!()));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn what_a_server_that_is_gone_held_is_free_on_postgres() {
    let Some((_, db)) = on_schema("behind") else { return };
    left_behind(&db);
}

fn counted(db: &Database) {
    let take = |name: &str, holder: &str| {
        Claim::take_among(db, ("work/", 2), name, holder, 60_000).unwrap_or_else(|error| panic!("{error}"))
    };
    let first = take("work/a", "one").unwrap_or_else(|| panic!("free"));
    assert!(take("work/b", "two").is_some());
    assert!(take("work/c", "two").is_none(), "two are live");
    assert!(take("work/a", "one").is_some(), "its own place does not count twice");
    let renewed = Claim::renew_all(db, "one", 120_000).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(renewed, std::slice::from_ref(&first));
    assert!(first.release(db).is_ok());
    assert_eq!(Claim::renew_all(db, "one", 60_000).ok(), Some(Vec::new()), "what was released is not renewed");
    assert!(take("work/c", "two").is_some());
    let shorter = Claim::renew_all(db, "two", 10).unwrap_or_default();
    assert_eq!(shorter.len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert_eq!(Claim::renew_all(db, "two", 10).map(|held| held.len()).ok(), Some(2), "a renewal never shortens a claim");
}

#[test]
fn a_place_is_taken_only_while_fewer_than_the_limit_are_live() {
    counted(&Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!()));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_place_is_taken_only_while_fewer_than_the_limit_are_live_on_postgres() {
    let Some((_, db)) = on_schema("counted") else { return };
    counted(&db);
}

#[test]
fn a_claim_has_one_holder_and_a_new_epoch_for_each_one() {
    claimed(&Database::sqlite_in_memory().unwrap_or_else(|_| unreachable!()));
}

pub(super) fn on_schema(name: &str) -> Option<(Target, Database)> {
    let url = std::env::var("DATABASE_TEST_URL").ok()?;
    let admin = Database::postgres(&Target { url: url.clone(), ca_file: String::new() }).unwrap_or_else(|error| panic!("{error}"));
    let schema = format!("db_{name}_{}", std::process::id());
    admin
        .write(|conn| conn.batch(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}")))
        .unwrap_or_else(|error| panic!("{error}"));
    let joined = if url.contains('?') { '&' } else { '?' };
    let target = Target { url: format!("{url}{joined}options=-csearch_path%3D{schema}"), ca_file: String::new() };
    let db = Database::postgres(&target).unwrap_or_else(|error| panic!("{error}"));
    Some((target, db))
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_claim_behaves_the_same_on_postgres() {
    let Some((_, db)) = on_schema("claims") else { return };
    claimed(&db);
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn writes_of_two_servers_run_one_after_the_other_and_one_claim_wins() {
    let Some((target, first)) = on_schema("serial") else { return };
    let second = Database::postgres(&target).unwrap_or_else(|error| panic!("{error}"));
    first.write(|conn| conn.batch("CREATE TABLE n (value BIGINT NOT NULL); INSERT INTO n VALUES (0)")).unwrap_or_else(|error| panic!("{error}"));
    let count = |db: &Database| {
        for _ in 0..40 {
            db.write(|conn| {
                let now = conn.one::<i64>("SELECT value FROM n", &[])?.unwrap_or(0);
                conn.execute("UPDATE n SET value = ?1", args![now + 1])
            })
            .unwrap_or_else(|error| panic!("{error}"));
        }
    };
    let won = std::thread::scope(|scope| {
        let workers: Vec<_> = [&first, &first, &second, &second].into_iter().map(|db| scope.spawn(move || count(db))).collect();
        let racers: Vec<_> = (0..8)
            .map(|at| {
                let db = if at % 2 == 0 { &first } else { &second };
                scope.spawn(move || Claim::take(db, "race", &at.to_string(), 60_000).unwrap_or_else(|error| panic!("{error}")).is_some())
            })
            .collect();
        workers.into_iter().for_each(|worker| worker.join().unwrap_or_else(|_| panic!("a worker stopped")));
        racers.into_iter().map(|racer| racer.join().unwrap_or(false)).filter(|won| *won).count()
    });
    assert_eq!(won, 1);
    assert_eq!(first.read(|conn| conn.one::<i64>("SELECT value FROM n", &[])).ok().flatten(), Some(160));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn what_one_server_tells_another_hears_only_once_it_is_committed() {
    let Some((target, first)) = on_schema("listen") else { return };
    let second = Database::postgres(&target).unwrap_or_else(|error| panic!("{error}"));
    let (sender, receiver) = std::sync::mpsc::channel();
    let hear: std::sync::Arc<dyn Fn(Heard) + Send + Sync> = std::sync::Arc::new(move |heard| {
        let _ = sender.send(heard);
    });
    let listening = second.listen("items", hear).unwrap_or_else(|error| panic!("{error}"));
    assert!(listening.is_some());
    let wait = std::time::Duration::from_secs(10);
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Again));
    let refused: Result<()> = first.write(|conn| {
        tell(conn, "items", "lost")?;
        Err(Error::Setup("rolled back".into()))
    });
    assert!(refused.is_err());
    first.write(|conn| tell(conn, "items", "kept")).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Told("kept".into())));
    assert!(first.write(|conn| tell(conn, "items", &"x".repeat(9_000))).is_err());
    assert!(second.listen("not a channel", std::sync::Arc::new(|_| {})).is_err());
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_slow_read_does_not_hold_the_others_and_an_error_leaves_the_connection_usable() {
    let Some((_, db)) = on_schema("pool") else { return };
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| db.read(|conn| conn.query("SELECT pg_sleep(1)::TEXT", &[]).map(drop)).unwrap_or_else(|error| panic!("{error}")));
        }
    });
    assert!(started.elapsed() < std::time::Duration::from_millis(2_500), "{:?}", started.elapsed());
    let waits = db.read(|conn| conn.one::<String>("SELECT current_setting('lock_timeout')", &[])).ok().flatten();
    assert_eq!(waits.as_deref(), Some("30s"));
    for _ in 0..20 {
        assert!(db.write(|conn| conn.batch("SELECT nothing FROM nowhere")).is_err());
    }
    assert_eq!(db.read(|conn| conn.one::<i64>("SELECT 1::BIGINT", &[])).ok().flatten(), Some(1));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn every_channel_of_a_server_is_heard_on_one_connection_and_a_dropped_one_is_silent() {
    let Some((target, first)) = on_schema("ears") else { return };
    let second = Database::postgres(&target).unwrap_or_else(|error| panic!("{error}")).hearing_with(&first);
    let wait = std::time::Duration::from_secs(10);
    let listen = |db: &Database, channel: &str| {
        let (sender, receiver) = std::sync::mpsc::channel();
        let hear: std::sync::Arc<dyn Fn(Heard) + Send + Sync> = std::sync::Arc::new(move |heard| {
            let _ = sender.send(heard);
        });
        let listener = db.listen(channel, hear).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Again));
        (listener, receiver)
    };
    let (_items, items) = listen(&first, "items");
    let (state, states) = listen(&second, "state");
    let (_more, more) = listen(&second, "items");
    assert_eq!((first.listening(), second.listening()), (1, 1));
    let named = "SELECT COUNT(*) FROM pg_stat_activity WHERE query LIKE 'LISTEN db_ears_%'";
    assert_eq!(first.read(|conn| conn.one::<i64>(named, &[])).ok().flatten(), Some(1));
    first.write(|conn| tell(conn, "state", "s")).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(states.recv_timeout(wait).ok(), Some(Heard::Told("s".into())));
    drop(state);
    first.write(|conn| tell(conn, "state", "late")).unwrap_or_else(|error| panic!("{error}"));
    first.write(|conn| tell(conn, "items", "i")).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(items.recv_timeout(wait).ok(), Some(Heard::Told("i".into())));
    assert_eq!(more.recv_timeout(wait).ok(), Some(Heard::Told("i".into())));
    assert!(states.try_recv().is_err());
    assert_eq!(first.connections(), CONNECTIONS);
}
