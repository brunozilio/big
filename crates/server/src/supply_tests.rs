use std::sync::atomic::{AtomicUsize, Ordering};

use objects::testing::Place;
use packages::Package;

use super::*;

fn packed(folder: &Path, text: &str) -> std::path::PathBuf {
    let tree = folder.join(text).join("agents");
    std::fs::create_dir_all(&tree).expect("tree");
    std::fs::write(tree.join("a.ts"), text).expect("text");
    let archive = folder.join(format!("{text}.tar.gz"));
    let mut tar = std::process::Command::new("tar");
    let ran = tar.arg("-czf").arg(&archive).arg("-C").arg(folder.join(text)).arg(".").status();
    assert!(ran.expect("tar").success());
    archive
}

fn published(objects: &Objects, folder: &Path, text: &str) {
    let kept = Kept::on(objects.clone());
    let sha256 = kept.upload(&packed(folder, text)).expect("uploaded");
    let package = Package { name: "flow".into(), sha256, ..Package::default() };
    kept.change(&mut |now| Ok(Some(now.with(package.clone())))).expect("listed");
}

#[test]
fn a_server_installs_before_it_starts_and_takes_later_what_another_publishes() {
    let place = Place::start();
    let [one, two, work] = [0, 1, 2].map(|_| tempfile::tempdir().expect("folder"));
    let remote = Objects::remote(one.path(), place.remote("app"));
    assert!(!first(one.path(), &Objects::folder(one.path())).expect("a folder installs nothing").changed);
    published(&remote, work.path(), "v1");
    let began = first(one.path(), &remote).expect("installed");
    assert!(began.changed);
    let store = Arc::new(Store::open(&one.path().join("app.db"), 0).expect("store"));
    let supply = Supply::started(began, &store).expect("started");
    let text = || std::fs::read_to_string(one.path().join("links/flow/agents/a.ts")).expect("text");
    assert_eq!((text().as_str(), packages::running().map(|now| now.packages)), ("v1", Some(1)));

    published(&Objects::remote(two.path(), place.remote("app")), work.path(), "v2");
    let reloads = AtomicUsize::new(0);
    let reload = || {
        reloads.fetch_add(1, Ordering::SeqCst);
    };
    supply.turn(&reload).expect("taken");
    supply.turn(&reload).expect("nothing new");
    assert_eq!((text().as_str(), reloads.load(Ordering::SeqCst)), ("v2", 1));
    assert_eq!(packages::running().map(|now| now.packages), Some(2));
}

#[test]
fn a_server_with_everything_on_disk_starts_while_the_storage_does_not_answer_and_an_empty_one_does_not() {
    let place = Place::start();
    let [one, work] = [0, 1].map(|_| tempfile::tempdir().expect("folder"));
    let remote = Objects::remote(one.path(), place.remote("app"));
    published(&remote, work.path(), "v1");
    first(one.path(), &remote).expect("installed");
    place.refuse(&[503; 8]);
    let began = first(one.path(), &remote).expect("starts with what it has");
    assert!(behind().is_some() && !began.changed);
    let store = Arc::new(Store::open(&one.path().join("app.db"), 0).expect("store"));
    let supply = Supply::started(began, &store).expect("started");
    assert_eq!(packages::running().map(|now| now.packages), Some(1));
    place.refuse(&[]);
    published(&remote, work.path(), "v2");
    supply.turn(&|| {}).expect("it answers again");
    assert_eq!((behind(), packages::running().map(|now| now.packages)), (None, Some(2)));

    std::fs::remove_dir_all(one.path().join("links")).expect("half of it is gone");
    place.refuse(&[503; 8]);
    assert!(first(one.path(), &remote).is_err(), "what is there is not complete");
    place.refuse(&[503; 8]);
    let empty = tempfile::tempdir().expect("empty");
    assert!(first(empty.path(), &Objects::remote(empty.path(), place.remote("app"))).is_err());
}

#[test]
fn a_turn_goes_on_only_where_the_content_it_began_with_is_installed() {
    let data = tempfile::tempdir().expect("data");
    let open = || Arc::new(Store::open(&data.path().join("app.db"), 0).expect("store"));
    let (one, two) = (open(), open());
    Pinned::open(Arc::new(Stored(Arc::clone(&one)))).expect("tables");
    assert!(turn_begins(&one, "s", true).is_ok(), "the content of one machine alone never waits");
    packages::run(5, "five", 0);
    assert!(turn_begins(&one, "s", true).is_ok());
    packages::run(4, "four", 0);
    let late = turn_begins(&two, "s", false).expect_err("the other server does not have it yet");
    assert_eq!((late.status, late.code), (StatusCode::SERVICE_UNAVAILABLE, "content_behind"));
    assert!(turn_begins(&two, "new", false).is_ok());
    let ahead = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(200));
        packages::run(6, "six", 0);
    });
    assert!(turn_begins(&two, "s", true).is_ok(), "it waits until it is installed");
    ahead.join().expect("joined");
    packages::run(5, "five", 0);
    assert!(turn_begins(&one, "s", false).is_err(), "the turn recorded what it began with");
}

#[test]
fn a_server_whose_packages_do_not_verify_does_not_start() {
    let place = Place::start();
    let (one, work) = (tempfile::tempdir().expect("one"), tempfile::tempdir().expect("work"));
    let remote = Objects::remote(one.path(), place.remote("app"));
    let package = Package { name: "flow".into(), sha256: "a".repeat(64), ..Package::default() };
    Kept::on(remote.clone()).change(&mut |now| Ok(Some(now.with(package.clone())))).expect("listed");
    assert!(first(one.path(), &remote).is_err_and(|why| why.contains("does not start") && why.contains("flow")));
    published(&remote, work.path(), "fine");
    assert!(first(one.path(), &remote).is_ok());
}
