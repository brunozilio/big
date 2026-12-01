#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use content::generation::{Generation, Pin, Pins};
use content::{Edit, Refused, Shelf};
use database::{Database, Heard, Target};
use packages::{CHANNEL, Edits, Pinned, Reach};

struct Here(Database);

impl Reach for Here {
    fn database(&self) -> &Database {
        &self.0
    }
}

struct World {
    reaches: Vec<Arc<Here>>,
    _folder: tempfile::TempDir,
    dropped: Option<(String, String)>,
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some((url, schema)) = self.dropped.take() {
            run(&url, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
        }
    }
}

fn run(url: &str, sql: &str) {
    let admin = Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() }).expect("the database");
    admin.write(|conn| conn.batch(sql)).expect("the statement runs");
}

fn sqlite() -> World {
    let folder = tempfile::tempdir().expect("folder");
    let open = || Arc::new(Here(Database::sqlite(&folder.path().join("a.db")).expect("database")));
    World { reaches: vec![open(), open(), open()], _folder: folder, dropped: None }
}

fn postgres() -> Option<World> {
    let url = platform::environment::var("DATABASE_TEST_URL").filter(|url| !url.is_empty())?;
    let token = platform::crypto::hex(&platform::crypto::random(8).expect("random"));
    let schema = format!("t_{token}");
    run(&url, &format!("CREATE SCHEMA {schema}"));
    let joint = if url.contains('?') { '&' } else { '?' };
    let target = Target { url: format!("{url}{joint}options=-csearch_path%3D{schema}"), ca_file: String::new() };
    let open = || Arc::new(Here(Database::postgres(&target).expect("database").scoped("store", 3)));
    let folder = tempfile::tempdir().expect("folder");
    Some(World { reaches: vec![open(), open(), open()], _folder: folder, dropped: Some((url, schema)) })
}

fn edits(world: &World, at: usize, root: &Path) -> Edits {
    Edits::open(Arc::clone(&world.reaches[at]) as Arc<dyn Reach>, root, Box::new(|| {})).expect("edits")
}

fn text(root: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(root.join(path)).ok()
}

fn roots() -> [tempfile::TempDir; 3] {
    [0, 1, 2].map(|_| tempfile::tempdir().expect("root"))
}

fn an_edit_reaches_every_server(world: &World) {
    let roots = roots();
    let (one, two) = (edits(world, 0, roots[0].path()), edits(world, 1, roots[1].path()));
    one.change(&[Edit::of("agents/mine.ts", Some("first"))], "ana").expect("created");
    assert_eq!(text(roots[0].path(), "agents/mine.ts").as_deref(), Some("first"));
    assert_eq!(two.sync().expect("synced"), ["agents/mine.ts"]);
    assert_eq!(text(roots[1].path(), "agents/mine.ts").as_deref(), Some("first"));
    assert_eq!((one.revision("agents/mine.ts"), two.revision("agents/mine.ts")), (1, 1));

    let seen = Some(1);
    two.change(&[Edit::of("agents/mine.ts", Some("two")).seen(seen)], "bia").expect("saved");
    let late = one.change(&[Edit::of("agents/mine.ts", Some("late")).seen(seen)], "ana");
    assert_eq!(late, Err(Refused::Overtaken));
    assert_eq!(text(roots[0].path(), "agents/mine.ts").as_deref(), Some("two"), "the late one sees what there is");

    let moved = [Edit::of("agents/other.ts", Some("two")).seen(Some(0)), Edit::of("agents/mine.ts", None).seen(Some(2))];
    one.change(&moved, "ana").expect("moved");
    two.sync().expect("synced");
    assert_eq!((text(roots[1].path(), "agents/mine.ts"), one.head()), (None, 4));
    let half = [Edit::of("agents/third.ts", Some("x")).seen(Some(0)), Edit::of("agents/other.ts", None).seen(Some(9))];
    assert_eq!(two.change(&half, "bia"), Err(Refused::Overtaken));
    assert_eq!(text(roots[1].path(), "agents/third.ts"), None, "all or nothing");

    std::fs::create_dir_all(roots[2].path().join("agents")).expect("dir");
    std::fs::write(roots[2].path().join("agents/mine.ts"), "stale").expect("stale");
    let empty = edits(world, 2, roots[2].path());
    empty.sync().expect("restart");
    assert_eq!(text(roots[2].path(), "agents/other.ts").as_deref(), Some("two"));
    assert_eq!(text(roots[2].path(), "agents/mine.ts"), None, "what was removed is removed here too");
}

fn only_one_of_the_edits_made_at_once_wins(world: &World) {
    let roots = roots();
    let servers: Vec<Edits> = (0..3).map(|at| edits(world, at, roots[at].path())).collect();
    let wins = std::thread::scope(|scope| {
        let tries: Vec<_> = servers
            .iter()
            .enumerate()
            .map(|(at, server)| {
                scope.spawn(move || {
                    server.change(&[Edit::of("agents/raced.ts", Some(&format!("by {at}"))).seen(Some(0))], "x").is_ok()
                })
            })
            .collect();
        tries.into_iter().filter(|_| true).map(|one| one.join().expect("joined")).filter(|won| *won).count()
    });
    assert_eq!(wins, 1);
    let texts: Vec<Option<String>> = servers
        .iter()
        .zip(&roots)
        .map(|(server, root)| {
            server.sync().expect("synced");
            text(root.path(), "agents/raced.ts")
        })
        .collect();
    assert!(texts[0].is_some() && texts.iter().all(|one| *one == texts[0]), "{texts:?}");
}

fn what_a_machine_had_is_brought_once_or_set_aside(world: &World) {
    let roots = roots();
    let path = "agents/zz-mine.ts";
    for (at, body) in [(0, "here"), (1, "elsewhere"), (2, "drifted")] {
        std::fs::create_dir_all(roots[at].path().join("agents")).expect("dir");
        std::fs::write(roots[at].path().join(path), body).expect("text");
    }
    let (one, two) = (edits(world, 0, roots[0].path()), edits(world, 1, roots[1].path()));
    assert_eq!(one.bring("").expect("brought"), [path]);
    assert!(one.bring("").expect("again").is_empty());
    assert!(two.bring("").expect("already there").is_empty());
    two.sync().expect("synced");
    assert_eq!(text(roots[1].path(), path).as_deref(), Some("here"));
    let third = edits(world, 2, roots[2].path());
    std::fs::write(roots[2].path().join("agents/zz-drift.ts"), "only here").expect("text");
    third.sync().expect("synced");
    assert_eq!(third.set_aside().expect("aside"), ["agents/zz-drift.ts"]);
    assert_eq!(text(roots[2].path(), "agents/zz-drift.ts"), None);
    assert_eq!(text(roots[2].path(), ".aside/agents/zz-drift.ts").as_deref(), Some("only here"));
    assert_eq!(text(roots[2].path(), path).as_deref(), Some("here"));
}

fn an_item_keeps_the_code_it_started_with(world: &World) {
    let open = |at: usize| Pinned::open(Arc::clone(&world.reaches[at]) as Arc<dyn Reach>).expect("pins");
    let (one, two) = (open(0), open(1));
    let pin = |text: &str| Pin {
        generation: Generation::default(),
        modules: vec![("workflow.ts".to_owned(), text.to_owned())],
    };
    assert_eq!(one.pin("item", &pin("v1")).expect("begun"), pin("v1"));
    assert_eq!(two.pin("item", &pin("v2")).expect("taken over"), pin("v1"));
    let before = one.stamp("item").expect("stamp").expect("there");
    two.pin("second", &pin("v1")).expect("pinned");
    two.replace("item", &pin("v2")).expect("run again");
    assert_ne!(one.stamp("item").expect("stamp"), Some(before), "the others see that it was replaced");
    assert_eq!(one.pinned("item").expect("read"), Some(pin("v2")));
    two.forget("item").expect("ended");
    assert_eq!(one.pinned("second").expect("read"), Some(pin("v1")), "another item still uses that code");
    assert_eq!((one.pinned("item").expect("read"), one.stamp("item").expect("stamp")), (None, None));
    let mut tries = std::thread::scope(|scope| {
        let each = [(&one, pin("a")), (&two, pin("b"))];
        let running = each.map(|(pins, mine)| scope.spawn(move || pins.pin("raced", &mine).expect("started")));
        running.map(|one| one.join().expect("joined")).to_vec()
    });
    tries.dedup();
    assert_eq!(tries.len(), 1, "both run the same code");
}

macro_rules! both {
    ($($name:ident),*) => {
        $(mod $name {
            #[test]
            fn on_sqlite() {
                super::$name(&super::sqlite());
            }

            #[test]
            #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
            fn on_postgres() {
                if let Some(world) = super::postgres() {
                    super::$name(&world);
                }
            }
        })*
    };
}

both!(
    an_edit_reaches_every_server,
    only_one_of_the_edits_made_at_once_wins,
    what_a_machine_had_is_brought_once_or_set_aside,
    an_item_keeps_the_code_it_started_with
);

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn the_other_servers_hear_an_edit() {
    let Some(world) = postgres() else { return };
    let roots = roots();
    let (one, two) = (edits(&world, 0, roots[0].path()), Arc::new(edits(&world, 1, roots[1].path())));
    let (heard, told) = std::sync::mpsc::channel();
    let hear: Arc<dyn Fn(Heard) + Send + Sync> = Arc::new(move |what| {
        let _ = heard.send(what);
    });
    let listener = world.reaches[1].database().listen(CHANNEL, hear).expect("listening").expect("a listener");
    assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(Heard::Again));
    one.change(&[Edit::of("agents/told.ts", Some("x"))], "ana").expect("saved");
    assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(Heard::Told("edits".into())));
    two.sync().expect("synced");
    assert_eq!(text(roots[1].path(), "agents/told.ts").as_deref(), Some("x"));
    drop(listener);
}
