#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use std::sync::Barrier;
use std::time::Duration;

use common::Fresh;
use store::{Posted, Posting, Store};

const HOLD: Duration = Duration::from_secs(60);

fn asked<'a>(id: &'a str, sender: &'a str, target: &'a str) -> Posting<'a> {
    Posting {
        id,
        sender,
        sender_title: "Login",
        target,
        text: "which branch?",
        reply_to: None,
        exposure: "[]",
        by: None,
        keep: Duration::from_secs(3600),
        most: 40,
    }
}

fn post(store: &Store, posting: &Posting<'_>) -> Posted {
    let posted = store.post_message(posting).expect("posted");
    store.release_messages(posting.id).expect("offered");
    posted
}

fn ids(letters: Vec<store::Letter>) -> Vec<String> {
    letters.into_iter().map(|letter| letter.id).collect()
}

fn a_message_waits_for_its_target_and_is_read_once(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    one.post_message(&asked("m1", "login", "reset")).expect("sent");
    assert!(two.awaited_messages().expect("awaited").is_empty(), "held while it is offered to whoever waits for it");
    one.release_messages("m1").expect("offered");
    assert_eq!(one.post_message(&asked("m1", "login", "reset")).expect("again"), Posted::Sent, "the same id is one message");
    assert_eq!(two.awaited_messages().expect("awaited"), ["reset"]);
    assert!(two.take_messages("login", "run", HOLD).expect("none").is_empty());
    assert_eq!(ids(two.take_messages("reset", "run", HOLD).expect("taken")), ["m1"]);
    assert!(one.take_messages("reset", "other", HOLD).expect("held").is_empty());
    two.read_messages("other", &["m1".to_owned()]).expect("not its holder");
    assert_eq!(two.message("m1").expect("read").expect("kept").state, "delivered");
    two.read_messages("run", &["m1".to_owned()]).expect("read");
    assert!(one.awaited_messages().expect("awaited").is_empty());
    assert!(one.wrote_to("login", "reset").expect("wrote") && !one.wrote_to("reset", "login").expect("wrote"));
}

fn a_message_whose_reader_died_is_delivered_again(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    post(&one, &asked("m1", "login", "reset"));
    assert_eq!(ids(one.take_messages("reset", "dead", Duration::ZERO).expect("taken")), ["m1"]);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(ids(two.take_messages("reset", "alive", HOLD).expect("again")), ["m1"]);
    two.release_messages("alive").expect("given back");
    assert_eq!(ids(one.take_messages("reset", "third", HOLD).expect("again")), ["m1"]);
    assert!(two.take_messages("reset", "late", HOLD).expect("held").is_empty());
    let gone = Posting { keep: Duration::ZERO, ..asked("m2", "login", "reset") };
    post(&one, &gone);
    std::thread::sleep(Duration::from_millis(5));
    assert!(one.take_messages("reset", "late", HOLD).expect("expired").is_empty());
    assert_eq!(one.forget_messages(Duration::ZERO).expect("forgotten"), 1);
}

fn two_servers_never_take_the_same_message(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    for n in 0..5 {
        post(&one, &asked(&format!("m{n}"), "login", "reset"));
        let start = Barrier::new(2);
        let take = |store: &Store, who: &str| {
            start.wait();
            store.take_messages("reset", who, HOLD).expect("taken").len()
        };
        let taken = std::thread::scope(|scope| {
            let first = scope.spawn(|| take(&one, "a"));
            let second = scope.spawn(|| take(&two, "b"));
            first.join().expect("first") + second.join().expect("second")
        });
        assert_eq!(taken, 1);
    }
}

fn two_tasks_stop_after_a_number_of_messages_until_the_person_writes(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    let within = |id: &'static str, sender, target| Posting { most: 2, ..asked(id, sender, target) };
    let post = |posting: Posting<'_>| post(&store, &posting);
    assert_eq!(post(within("m1", "login", "reset")), Posted::Sent);
    assert_eq!(post(within("m2", "reset", "login")), Posted::Sent);
    assert_eq!(post(within("m3", "login", "reset")), Posted::TooMany);
    assert_eq!(post(Posting { by: Some("ana"), ..within("m4", "login", "reset") }), Posted::Sent, "a person is not limited");
    assert_eq!(post(within("m5", "login", "reset")), Posted::Sent);
    store.block_messages("reset", "login", "ana").expect("blocked");
    assert_eq!(store.blocked_messages("login").expect("blocked"), ["reset"]);
    assert_eq!(post(within("m6", "login", "reset")), Posted::Blocked);
    store.unblock_messages("login", "reset").expect("unblocked");
    assert_eq!(post(within("m7", "login", "reset")), Posted::Sent);
    assert_eq!(store.blocked_by("reset", "login").expect("by"), None);
    assert!(store.may_wake("reset", 1).expect("first") && !store.may_wake("reset", 1).expect("second"));
    store.heard_from_person("reset").expect("heard");
    assert!(store.may_wake("reset", 1).expect("again"));
    assert_eq!(store.messages_of("login").expect("all").len(), 5);
}

fn a_wake_given_back_may_be_used_again(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    assert!(one.may_wake("reset", 1).expect("first"));
    one.not_woken("reset").expect("given back");
    assert!(two.may_wake("reset", 1).expect("again") && !one.may_wake("reset", 1).expect("spent"));
    one.heard_from_person("reset").expect("heard");
    one.not_woken("reset").expect("nothing to give back");
    assert!(one.may_wake("reset", 1).expect("one") && !one.may_wake("reset", 1).expect("not two"));
}

scenarios!(
    a_message_waits_for_its_target_and_is_read_once,
    a_message_whose_reader_died_is_delivered_again,
    two_servers_never_take_the_same_message,
    a_wake_given_back_may_be_used_again,
    two_tasks_stop_after_a_number_of_messages_until_the_person_writes,
);
