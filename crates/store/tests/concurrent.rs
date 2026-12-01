#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use std::sync::{Arc, Barrier};

use common::Fresh;
use domain::billing::Cost;
use domain::quota::Scope;
use domain::workflow::{ItemId, WorkflowEvent};
use serde_json::json;
use store::fence::{self, Claim};
use store::{Appending, Ceiling, Error, LinkOf, Notice, Pending, Spent, Store};

fn created(id: &ItemId) -> WorkflowEvent {
    WorkflowEvent::ItemCreated { id: id.clone(), workflow: "flow".into(), parent: None, input: json!({}) }
}

fn made(store: &Store, id: &str) -> ItemId {
    let id = ItemId::from(id);
    store.create(&id, &Appending::of(&[created(&id)])).expect("create").expect("fresh");
    id
}

fn both<T: Send>(first: impl Fn() -> T + Sync, second: impl Fn() -> T + Sync) -> (T, T) {
    let start = Barrier::new(2);
    std::thread::scope(|scope| {
        let one = scope.spawn(|| {
            start.wait();
            first()
        });
        let two = scope.spawn(|| {
            start.wait();
            second()
        });
        (one.join().expect("first"), two.join().expect("second"))
    })
}

fn one_of_two_servers_creates_an_item(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    for n in 0..5 {
        let id = ItemId::from(format!("i{n}"));
        let create = |store: &Store| {
            store.create(&id, &Appending::of(&[created(&id)])).expect("create").is_some()
        };
        let (first, second) = both(|| create(&one), || create(&two));
        assert!(first != second, "only one of them created it");
        assert_eq!(one.events(&id, 0).expect("events").len(), 1);
    }
}

fn two_writers_of_one_version_never_lose_and_never_mix(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(4), place.open(4));
    let id = made(&one, "i1");
    let write = |store: &Store, who: &str| {
        let mut written = 0;
        let mut refused = 0;
        while written < 15 {
            let version = store.version_of(&id).expect("read").expect("item");
            let named = [WorkflowEvent::Named { title: format!("{who}{written}") }, WorkflowEvent::StatusSet(who.into())];
            match store.append_at(&id, version, &named).expect("asked") {
                Some(_) => written += 1,
                None => refused += 1,
            }
        }
        refused
    };
    both(|| write(&one, "a"), || write(&two, "b"));
    let events = one.events(&id, 0).expect("events");
    assert_eq!(events.len(), 61);
    let kept = one.item(&id).expect("read").expect("item");
    assert_eq!(kept.version, 61);
    assert_eq!(two.load(&id).expect("rebuilt"), Some(kept), "the projection says what the log says");
}

fn a_server_that_lost_its_claim_writes_nothing(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    let id = made(&one, "i1");
    let stale = Arc::new(one.take_claim("item/i1", "one", 60_000).expect("take").expect("free"));
    let named = [WorkflowEvent::Named { title: "kept".into() }];
    let kept = fence::inside(Some(Arc::clone(&stale)), || one.append_at(&id, 1, &named));
    assert!(kept.expect("written").is_some());
    one.release_claim(&stale).expect("released");
    let next = two.take_claim("item/i1", "two", 60_000).expect("take").expect("free");
    assert_eq!(next.epoch, stale.epoch + 1);
    let inside = |claim: &Arc<Claim>| {
        fence::inside(Some(Arc::clone(claim)), || {
            let append = one.append_at(&id, 2, &named).map(|_| ());
            let made = one.create(&ItemId::from("i2"), &Appending::of(&named)).map(|_| ());
            let seen = one.mark_seen("c", "e").map(|_| ());
            let moved = one.move_cursor("c", None, "1").map(|_| ());
            [append, made, seen, moved]
        })
    };
    for refused in inside(&stale) {
        assert!(matches!(refused, Err(Error::Lost(_))), "{refused:?}");
    }
    assert_eq!(one.version_of(&id).expect("read"), Some(2));
    assert_eq!(one.cursor("c").expect("read"), None);
    for kept in inside(&Arc::new(next)) {
        assert!(kept.is_ok(), "{kept:?}");
    }
}

fn a_cursor_moves_only_from_the_value_that_was_read(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    assert!(one.move_cursor("c", None, "1").expect("move"));
    assert!(!two.move_cursor("c", None, "0").expect("move"), "another already moved it");
    assert!(two.move_cursor("c", Some("1"), "2").expect("move"));
    assert!(!one.move_cursor("c", Some("1"), "1b").expect("move"), "it never goes back");
    assert_eq!(one.cursor("c").expect("read").as_deref(), Some("2"));
}

fn a_member_belongs_to_one_group_of_a_workflow_at_a_time(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    let (first, second, member) = (made(&one, "g1"), made(&one, "g2"), made(&one, "m"));
    let link = |store: &Store, group: &ItemId| {
        let version = store.version_of(group).expect("read").expect("group");
        let linked = [WorkflowEvent::Linked { item: member.clone() }];
        let link = Some(LinkOf { workflow: "bundle", member: &member });
        store.append_with(group, version, &Appending { events: &linked, notices: &[], link })
    };
    let (a, b) = both(|| link(&one, &first).is_ok(), || link(&two, &second).is_ok());
    assert!(a != b, "only one of the two groups keeps the member");
    let (holder, other) = if a { (&first, &second) } else { (&second, &first) };
    assert!(matches!(link(&one, other), Err(Error::Linked { .. })));
    assert!(one.item(other).expect("read").expect("group").links.is_empty(), "the refused write is refused whole");
    assert!(link(&two, holder).is_ok(), "linking again is harmless");
    let version = one.version_of(holder).expect("read").expect("group");
    one.append_at(holder, version, &[WorkflowEvent::Cancelled { reason: "x".into() }]).expect("cancel");
    assert!(link(&one, other).is_ok(), "a cancelled group lets its members go");
}

fn a_notice_is_kept_with_the_write_that_told_it_and_leaves_once_settled(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    let id = made(&store, "i1");
    let notice = |subject: &str| Notice {
        topic: "progress",
        subject: subject.into(),
        item: id.to_string(),
        data: "{}".into(),
    };
    let told = [notice("a"), notice("b")];
    let named = [WorkflowEvent::Named { title: "x".into() }];
    let refused = store.append_with(&id, 9, &Appending { events: &named, notices: &told, link: None });
    assert!(refused.expect("asked").is_none());
    assert!(store.pending_notices().expect("read").is_empty(), "nothing is told by a write that did not happen");
    store.append_with(&id, 1, &Appending { events: &named, notices: &told, link: None }).expect("asked").expect("kept");
    let pending = store.pending_notices().expect("read");
    let subjects = |all: &[Pending]| all.iter().map(|one| one.subject.clone()).collect::<Vec<_>>();
    assert_eq!(subjects(&pending), ["a", "b"]);
    store.settle_notice(&pending[0]).expect("settle");
    for _ in 0..4 {
        assert!(store.postpone_notice(&pending[1]).expect("postpone"));
    }
    assert_eq!(subjects(&store.pending_notices().expect("read")), ["b"]);
    assert!(!store.postpone_notice(&pending[1]).expect("postpone"), "it is given up after the last try");
    assert!(store.pending_notices().expect("read").is_empty());
}

fn spent(agent: &str, micros: u64) -> Spent {
    let cost = Cost { known_micros: micros, ..Cost::default() };
    Spent { at: 10, agent: agent.into(), owner: "ana".into(), cost, ..Spent::default() }
}

fn turns_that_start_together_never_hold_more_than_what_is_left(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    let claim = |store: &Store, n: usize| {
        store.take_claim(&format!("item/{n}"), "server", 60_000).expect("take").expect("free")
    };
    one.record_spend(&spent("dev", 400_000)).expect("spent");
    let ceiling = [Ceiling { scope: Scope::Agent, id: "dev", limit_micros: 1_000_000, since: 0 }];
    let hold = |store: &Store, n: usize, claim: &Claim| {
        let holds = store.hold_spend(&format!("turn{n}"), &spent("dev", 0), &ceiling, (2, claim)).expect("hold");
        holds[0]
    };
    let claims: Vec<Claim> = (0..8).map(|n| claim(&one, n)).collect();
    let (first, second) = both(
        || (0..4).map(|n| hold(&one, n, &claims[n]).granted_micros).sum::<u64>(),
        || (4..8).map(|n| hold(&two, n, &claims[n]).granted_micros).sum::<u64>(),
    );
    assert!(first + second <= 600_000, "{first} + {second}");
    assert!(first > 0 && second > 0);
    for n in 0..8 {
        two.release_spend(&format!("turn{n}")).expect("release");
    }
    assert_eq!(hold(&two, 0, &claims[0]).granted_micros, 300_000, "what was let go is free again");
    two.record_spend_of("turn0", &spent("dev", 100_000)).expect("spent");
    let next = hold(&one, 1, &claims[1]);
    assert_eq!((next.spent_micros, next.others_micros), (500_000, 200_000), "what was spent is not held twice");
    one.release_claim(&claims[0]).expect("the server of the first turn is gone");
    assert_eq!(hold(&one, 1, &claims[1]).others_micros, 0, "a dead server holds nothing");
    let refused = one.hold_spend("turn0", &spent("dev", 0), &ceiling, (2, &claims[0]));
    assert!(matches!(refused, Err(Error::Lost(_))));
}

fn an_older_projection_never_replaces_a_newer_one(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    let id = made(&store, "i1");
    for n in 0..5 {
        store.append(&id, &[WorkflowEvent::StatusSet(n.to_string())]).expect("append");
    }
    place.raw("UPDATE items SET state = 'x' WHERE id = 'i1'", &[]);
    let healed = store.item(&id).expect("healed").expect("item");
    assert_eq!((healed.version, healed.status.as_deref()), (6, Some("4")));
    place.raw("UPDATE items SET state = 'x', version = 9 WHERE id = 'i1'", &[]);
    assert_eq!(store.item(&id).expect("read").expect("item").version, 6);
    assert_eq!(store.version_of(&id).expect("read"), Some(9), "the row of a newer version is left alone");
}

scenarios!(
    one_of_two_servers_creates_an_item,
    two_writers_of_one_version_never_lose_and_never_mix,
    a_server_that_lost_its_claim_writes_nothing,
    a_cursor_moves_only_from_the_value_that_was_read,
    a_member_belongs_to_one_group_of_a_workflow_at_a_time,
    a_notice_is_kept_with_the_write_that_told_it_and_leaves_once_settled,
    turns_that_start_together_never_hold_more_than_what_is_left,
    an_older_projection_never_replaces_a_newer_one,
);

#[test]
#[ignore = "runs against the PostgreSQL named by DATABASE_TEST_URL"]
fn another_server_hears_each_item_written_and_never_its_own() {
    if !common::postgres_ready() {
        return;
    }
    let place = common::Place::postgres();
    let (one, two) = (place.open(0), place.open(0));
    let (sender, receiver) = std::sync::mpsc::channel();
    let hear = Arc::new(move |changed| {
        let _ = sender.send(changed);
    });
    let _listening = two.listen_items(hear).expect("listen").expect("postgres");
    let wait = std::time::Duration::from_secs(10);
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(store::Changed::Again));
    made(&two, "own");
    let id = made(&one, "i1");
    let change = store::Change { item: id.clone(), version: 1 };
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(store::Changed::Item(change)));
    one.append(&id, &[WorkflowEvent::Named { title: "n".into() }]).expect("append");
    let change = store::Change { item: id, version: 2 };
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(store::Changed::Item(change)));
}
