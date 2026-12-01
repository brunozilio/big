use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use super::*;
use crate::db::testing::{Place, on_postgres};

const OLD: [u8; 32] = [1; 32];
const NEW: [u8; 32] = [2; 32];

fn opened(place: &Place, key: [u8; 32], previous: Option<[u8; 32]>) -> RowSecretStore {
    RowSecretStore::open(&Shared::on(place.open(), Path::new("/srv")), key, previous).expect("open")
}

fn one(value: &str) -> Secrets {
    Secrets::from([("k".to_owned(), value.to_owned())])
}

fn soon(what: &str, mut seen: impl FnMut() -> bool) {
    let give_up = Instant::now() + Duration::from_secs(10);
    while !seen() {
        assert!(Instant::now() < give_up, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn a_secret_saved_on_one_server_is_read_on_another_and_never_in_the_clear(place: &Place) {
    let (a, b) = (opened(place, NEW, None), opened(place, NEW, None));
    let id = SecretId::new();
    assert_eq!(b.get(id), Ok(None));
    a.set(id, &one("very_secret")).expect("set");
    soon("the other server sees it", || b.get(id) == Ok(Some(one("very_secret"))));
    let text = a.kept.db.read(|conn| conn.one::<String>("SELECT sealed FROM sealed_secrets", &[]));
    assert!(!text.expect("row").expect("one").contains("very_secret"));
    b.delete(id).expect("deleted");
    soon("it is gone everywhere", || a.get(id) == Ok(None));
}

fn concurrent_updates_lose_nothing(place: &Place) {
    let stores = [opened(place, NEW, None), opened(place, NEW, None)];
    let id = SecretId::new();
    std::thread::scope(|scope| {
        for (at, store) in stores.iter().enumerate() {
            scope.spawn(move || {
                for turn in 0..10 {
                    let key = format!("{at}-{turn}");
                    store
                        .update(id, &mut |kept| {
                            kept.insert(key.clone(), String::new());
                        })
                        .expect("updated");
                }
            });
        }
    });
    soon("every update stayed", || stores[0].get(id).is_ok_and(|kept| kept.is_some_and(|kept| kept.len() == 20)));
}

fn one_refresh_at_a_time_and_the_second_sees_what_the_first_saved(place: &Place) {
    let stores = [opened(place, NEW, None), opened(place, NEW, None)];
    let id = SecretId::new();
    stores[0].set(id, &one("stale")).expect("set");
    let refreshed = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for store in &stores {
            let refreshed = &refreshed;
            scope.spawn(move || {
                let _ = store.get(id);
                let held = store.hold_for_refresh(id).expect("held");
                assert!(held.is_some());
                if store.get(id).expect("read") == Some(one("stale")) {
                    refreshed.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(300));
                    store.set(id, &one("fresh")).expect("saved");
                }
            });
        }
    });
    assert_eq!(refreshed.load(Ordering::SeqCst), 1);
}

fn while_the_key_rotates_both_versions_read_and_write(place: &Place) {
    let old = opened(place, OLD, None);
    let (kept, shared) = (SecretId::new(), SecretId::new());
    old.set(kept, &one("before")).expect("set");
    let new = opened(place, NEW, Some(OLD));
    assert_eq!(new.get(kept), Ok(Some(one("before"))));
    new.set(shared, &one("from the new")).expect("set");
    soon("the old server still reads", || old.get(shared) == Ok(Some(one("from the new"))));
    old.set(shared, &one("from the old")).expect("set");
    soon("the new server reads the old one's", || new.get(shared) == Ok(Some(one("from the old"))));
    if place.file_path().is_some() {
        new.kept.reseal_everything().expect("resealed");
    }
    let sealed = "SELECT COUNT(*) FROM sealed_secrets WHERE seal = ?1";
    let current = new.kept.current.named().to_owned();
    soon("everything is sealed with the new key as well", || {
        new.kept.db.read(|conn| conn.one::<i64>(sealed, args![current])).ok().flatten() == Some(2)
    });
    let after = opened(place, NEW, None);
    assert_eq!(after.get(shared), Ok(Some(one("from the old"))));
    assert_eq!(after.get(kept), Ok(Some(one("before"))));
    assert_eq!(after.unkept(), None);
    let left = after.kept.db.read(|conn| conn.one::<i64>("SELECT COUNT(*) FROM sealed_secrets", &[]));
    assert_eq!(left.ok().flatten(), Some(2), "nothing stays sealed with the key that was replaced");
}

fn a_secret_another_key_sealed_is_an_error_and_is_left_as_it_is(place: &Place) {
    let old = opened(place, OLD, None);
    let id = SecretId::new();
    old.set(id, &one("kept")).expect("set");
    let stranger = opened(place, NEW, None);
    assert!(stranger.unkept().is_some());
    assert!(stranger.get(id).is_err(), "a failure is not a disconnected account");
    assert!(stranger.set(id, &one("over it")).is_err());
    assert_eq!(old.get(id), Ok(Some(one("kept"))));
}

fn a_database_that_fails_is_an_error_and_not_a_disconnected_account(place: &Place) {
    let store = opened(place, NEW, None);
    let id = SecretId::new();
    store.set(id, &one("kept")).expect("set");
    let gone = store.kept.db.write(|conn| conn.batch("ALTER TABLE sealed_secrets RENAME TO hidden"));
    gone.expect("hidden");
    store.kept.cache.forget_all();
    assert!(store.get(id).is_err());
    let back = store.kept.db.write(|conn| conn.batch("ALTER TABLE hidden RENAME TO sealed_secrets"));
    back.expect("back");
    assert_eq!(store.get(id), Ok(Some(one("kept"))));
}

fn a_read_again_asks_the_database_only_when_something_changed(place: &Place) {
    let (reader, writer) = (opened(place, NEW, None), opened(place, NEW, None));
    let id = SecretId::new();
    writer.set(id, &one("a")).expect("set");
    soon("seen", || reader.get(id) == Ok(Some(one("a"))));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(reader.get(id), Ok(Some(one("a"))));
    let hidden = writer.kept.db.write(|conn| conn.batch("ALTER TABLE sealed_secrets RENAME TO hidden"));
    hidden.expect("hidden");
    assert_eq!(reader.get(id), Ok(Some(one("a"))), "the hot path does not ask the database");
    let back = writer.kept.db.write(|conn| conn.batch("ALTER TABLE hidden RENAME TO sealed_secrets"));
    back.expect("back");
    writer.set(id, &one("b")).expect("set");
    soon("the change is heard", || reader.get(id) == Ok(Some(one("b"))));
}

#[test]
fn read_elsewhere() {
    a_secret_saved_on_one_server_is_read_on_another_and_never_in_the_clear(&Place::file());
}

#[test]
fn concurrent() {
    concurrent_updates_lose_nothing(&Place::file());
}

#[test]
fn refresh() {
    one_refresh_at_a_time_and_the_second_sees_what_the_first_saved(&Place::file());
}

#[test]
fn rotation() {
    while_the_key_rotates_both_versions_read_and_write(&Place::file());
}

#[test]
fn another_key() {
    a_secret_another_key_sealed_is_an_error_and_is_left_as_it_is(&Place::file());
}

#[test]
fn failing() {
    a_database_that_fails_is_an_error_and_not_a_disconnected_account(&Place::file());
}

on_postgres!(
    read_elsewhere_on_postgres => a_secret_saved_on_one_server_is_read_on_another_and_never_in_the_clear,
    concurrent_on_postgres => concurrent_updates_lose_nothing,
    refresh_on_postgres => one_refresh_at_a_time_and_the_second_sees_what_the_first_saved,
    rotation_on_postgres => while_the_key_rotates_both_versions_read_and_write,
    another_key_on_postgres => a_secret_another_key_sealed_is_an_error_and_is_left_as_it_is,
    failing_on_postgres => a_database_that_fails_is_an_error_and_not_a_disconnected_account,
    hot_path_on_postgres => a_read_again_asks_the_database_only_when_something_changed,
);
