#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use std::collections::BTreeSet;

use common::{Fresh, Place};
use domain::principal::{Principal, UserId};
use domain::routing_rules::{AiRule, RoutingBook, Upgrade};
use serde_json::{Value, json};
use store::{CodeCheck, ConnectionRecord, DeviceAsked, FirstAdmin, Passkey, Store};

const EACH: usize = 8;

fn person(user: &str) -> Principal {
    Principal { user: UserId(user.to_owned()), email: format!("{user}@example.com"), name: user.to_owned() }
}

fn servers(place: &Place) -> [Store; 2] {
    [place.open(0), place.open(0)]
}

fn at_once<T: Send>(servers: &[Store; 2], work: impl Fn(&Store, usize) -> T + Sync) -> Vec<T> {
    let start = std::sync::Barrier::new(EACH * 2);
    std::thread::scope(|scope| {
        let running: Vec<_> = (0..EACH * 2)
            .map(|at| {
                let (work, start) = (&work, &start);
                let server = &servers[at % 2];
                scope.spawn(move || {
                    start.wait();
                    work(server, at)
                })
            })
            .collect();
        running.into_iter().map(|thread| thread.join().expect("the thread ends")).collect()
    })
}

fn times<T>(found: &[T], counted: impl Fn(&T) -> bool) -> usize {
    found.iter().filter(|one| counted(one)).count()
}

fn a_challenge_is_taken_by_one_server_only(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    for round in 0..5 {
        let id = format!("c-{round}");
        servers[0].put_challenge(&id, "passkey", "{}", 100).expect("put");
        let taken = at_once(&servers, |server, _| server.take_challenge(&id, "passkey", 10).expect("take"));
        assert_eq!(times(&taken, Option::is_some), 1);
    }
}

fn the_tries_of_a_code_are_counted_together(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    servers[0].put_code("ana@example.com", "right", 100).expect("put");
    let tried = at_once(&servers, |server, _| server.check_code("ana@example.com", "wrong", 10, 5).expect("try"));
    assert_eq!(times(&tried, |found| *found == CodeCheck::Wrong), 5);
    let late = servers[1].check_code("ana@example.com", "right", 10, 5).expect("late");
    assert_eq!(late, CodeCheck::Gone, "the tries are over on every server");
    let again = servers[1].put_code_unless_recent("ana@example.com", "other", 200, 60).expect("asked");
    assert!(!again, "running out of tries does not bring the next code earlier");
}

fn a_right_code_opens_one_session_only(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    servers[0].put_code("ana@example.com", "right", 100).expect("put");
    let tried = at_once(&servers, |server, _| server.check_code("ana@example.com", "right", 10, 99).expect("try"));
    assert_eq!(times(&tried, |found| *found == CodeCheck::Matched), 1);
}

fn one_code_is_sent_when_every_server_is_asked(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let put = at_once(&servers, |server, at| {
        server.put_code_unless_recent("ana@example.com", &format!("c{at}"), 700, 40).expect("asked")
    });
    assert_eq!(times(&put, |put| *put), 1);
    assert!(servers[1].put_code_unless_recent("ana@example.com", "next", 800, 700).expect("later"));
}

fn the_tries_of_a_login_are_counted_together(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let tried = at_once(&servers, |server, _| server.try_login("ana", 10, 5, 300).expect("try"));
    assert_eq!(times(&tried, |tried| *tried), 5);
    assert!(servers[0].login_locked("ana", 11).expect("locked") && servers[1].login_locked("ana", 11).expect("locked"));
    assert!(servers[1].try_login("ana", 311, 5, 300).expect("over"));
    servers[0].login_succeeded("ana").expect("cleared");
    assert!(!servers[1].login_locked("ana", 11).expect("cleared"));
}

fn a_passkey_counter_is_used_once_and_never_goes_back(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let key = Passkey {
        id: "k1".into(),
        user: UserId("ana".into()),
        public_key: vec![1],
        algorithm: -7,
        counter: 3,
        name: "Mac".into(),
        created: 5,
        used: None,
    };
    servers[0].add_passkey(&key).expect("add");
    let used = at_once(&servers, |server, _| server.used_passkey("k1", 7, 9).expect("used"));
    assert_eq!(times(&used, |used| *used), 1);
    at_once(&servers, |server, at| server.used_passkey("k1", 10 + u32::try_from(at).unwrap_or(0), 9).expect("used"));
    assert_eq!(servers[1].passkey("k1").expect("read").expect("there").counter, 25, "the highest stays");
    assert!(!servers[0].used_passkey("k1", 24, 9).expect("cloned"));
}

fn the_first_administrator_is_claimed_once(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let claimed = at_once(&servers, |server, at| {
        let wanted = person(&format!("admin{at}"));
        let first = FirstAdmin { key: "claimed", configured: &[], wanted: &wanted, hash: "h", now: 1 };
        server.claim_first_admin(first).expect("asked")
    });
    let who: Vec<&Principal> = claimed.iter().flatten().collect();
    assert_eq!(who.len(), 1);
    for server in &servers {
        assert_eq!(server.preference("claimed").expect("read"), Some(json!([who[0].email])));
        assert_eq!(server.password_of(&who[0].user).expect("password"), Some("h".to_owned()));
        let wanted = person("late");
        let late = FirstAdmin { key: "claimed", configured: &[], wanted: &wanted, hash: "h", now: 2 };
        assert_eq!(server.claim_first_admin(late).expect("late"), None);
    }
}

fn a_configured_administrator_with_a_password_closes_the_setup(fresh: Fresh) {
    let place = fresh();
    let [a, b] = servers(&place);
    let boss = person("boss");
    a.ensure_user(&boss, 1).expect("user");
    let configured = [boss.email.clone()];
    let wanted = person("other");
    let first = FirstAdmin { key: "claimed", configured: &configured, wanted: &wanted, hash: "h", now: 1 };
    a.set_password(&boss.user, "h", 1).expect("password");
    assert_eq!(b.claim_first_admin(first).expect("asked"), None);
    assert!(b.any_has_password(&configured).expect("asked"));
}

fn a_preference_changed_by_every_server_loses_nothing(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let marks = at_once(&servers, |server, at| {
        server
            .with_preferences(|kept| {
                let mut list: Vec<Value> =
                    kept.get("list")?.and_then(|found| found.as_array().cloned()).unwrap_or_default();
                list.push(json!(at));
                kept.set("list", &json!(list))
            })
            .expect("changed");
        server.preference_mark("list").expect("mark")
    });
    assert!(marks.iter().all(Option::is_some));
    let kept = servers[0].preference("list").expect("read").expect("there");
    assert_eq!(kept.as_array().map(Vec::len), Some(EACH * 2));
    let before = servers[1].preference_mark("list").expect("mark");
    assert_eq!(servers[0].preference_mark("list").expect("mark"), before);
    servers[0].set_preference("list", &json!([])).expect("set");
    assert_ne!(servers[1].preference_mark("list").expect("mark"), before);
    assert_eq!(servers[1].preference_mark("nothing").expect("mark"), None);
}

fn numbers_and_names_given_at_once_neither_repeat_nor_fail(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let numbers =
        at_once(&servers, |server, at| server.execution_number(&format!("service:{at}")).expect("a number"));
    assert_eq!(numbers.iter().collect::<BTreeSet<_>>().len(), EACH * 2);
    let same = at_once(&servers, |server, _| server.execution_number("service:same").expect("a number"));
    assert_eq!(same.iter().collect::<BTreeSet<_>>().len(), 1);
    let groups = at_once(&servers, |server, _| server.create_named_group("Platform").expect("a group"));
    assert_eq!(groups.iter().collect::<BTreeSet<_>>().len(), EACH * 2);
    let added = at_once(&servers, |server, at| {
        let wanted = Principal { user: UserId(format!("u{at}")), ..person("ana") };
        server.add_person(&wanted, 1).expect("asked")
    });
    assert_eq!(times(&added, |added| *added), 1);
}

fn roles_saved_at_once_end_as_one_of_the_lists(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let ana = UserId("ana".into());
    at_once(&servers, |server, at| {
        let roles = [format!("r{at}"), format!("s{at}")];
        server.set_roles(&ana, "assigned", &roles).expect("saved");
    });
    let held: Vec<String> = servers[1].roles_of(&ana).expect("read").into_iter().map(|held| held.role).collect();
    assert_eq!(held.len(), 2, "never the union of two saves: {held:?}");
    assert_eq!(held[0][1..], held[1][1..]);
}

fn book(at: usize) -> RoutingBook {
    let rules = (0..3).map(|n| AiRule { id: format!("{at}-{n}"), ..AiRule::default() }).collect();
    RoutingBook { rules, ..RoutingBook::default() }
}

fn routing_saved_at_once_ends_as_one_of_the_books_and_is_read_whole(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    servers[0].set_ai_routing(&book(99)).expect("first");
    let read = at_once(&servers, |server, at| {
        if at < EACH {
            server.set_ai_routing(&book(at)).expect("saved");
        }
        server.ai_routing(&Upgrade::default()).expect("read")
    });
    for found in read {
        assert_eq!(found.rules.len(), 3);
        let first = found.rules[0].id.split('-').next().map(str::to_owned);
        assert!(found.rules.iter().all(|rule| rule.id.split('-').next().map(str::to_owned) == first), "{found:?}");
    }
    let seen = servers[0].ai_routing(&Upgrade::default()).expect("read");
    let swapped = at_once(&servers, |server, at| {
        server.swap_ai_routing(&Upgrade::default(), &book(200 + at), |now| *now == seen).expect("asked")
    });
    assert_eq!(times(&swapped, |swapped| *swapped), 1);
}

fn connection(id: &str) -> ConnectionRecord {
    ConnectionRecord {
        id: id.to_owned(),
        provider: "p".into(),
        label: id.to_owned(),
        account: None,
        capabilities: vec!["a".into(), "b".into()],
        settings: json!({}),
    }
}

fn what_is_learned_about_a_connection_at_once_is_all_kept(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    servers[0].save_connection(&connection("c1")).expect("saved");
    at_once(&servers, |server, at| {
        let changed = server.change_connection("c1", |record| record.settings[format!("k{at}")] = json!(at));
        assert!(changed.expect("changed").is_some());
    });
    let kept = servers[1].connection("c1").expect("read").expect("there");
    assert_eq!(kept.settings.as_object().map(serde_json::Map::len), Some(EACH * 2));
    assert_eq!(servers[0].change_connection("gone", |_| ()).expect("asked"), None);
    at_once(&servers, |server, at| server.save_connection(&connection(&format!("n{at}"))).expect("saved"));
    let database = place.database();
    let seqs: Vec<i64> =
        database.read(|conn| conn.all("SELECT seq FROM connections", &[])).expect("the order of the connections");
    assert_eq!(seqs.iter().collect::<BTreeSet<_>>().len(), EACH * 2 + 1, "no two connections tie");
}

fn connector_memory_counts_every_swap(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    at_once(&servers, |server, _| {
        loop {
            let seen = server.connector_memory("c1", "count").expect("read");
            let seen: Value = seen.map_or(Value::Null, |text| serde_json::from_str(&text).expect("json"));
            let next = json!(seen.as_i64().unwrap_or(0) + 1);
            if server.swap_connector_memory("c1", "count", &seen, &next).expect("swap") {
                break;
            }
        }
    });
    assert_eq!(servers[1].connector_memory("c1", "count").expect("read"), Some((EACH * 2).to_string()));
}

fn what_a_session_read_is_seen_by_every_server(fresh: Fresh) {
    let place = fresh();
    let [a, b] = servers(&place);
    assert_eq!(b.exposure("mcp:s").expect("read"), None);
    a.open_exposure("mcp:s", 10).expect("open");
    assert_eq!(b.exposure("mcp:s").expect("read"), Some(Vec::new()));
    a.keep_exposure("mcp:s", &["one".into()], 11).expect("kept");
    b.keep_exposure("mcp:s", &["two".into(), "one".into()], 12).expect("kept");
    let mut seen = a.exposure("mcp:s").expect("read").expect("open");
    seen.sort();
    assert_eq!(seen, ["one", "two"]);
    b.keep_exposure("agent:s", &["three".into()], 1).expect("kept");
    b.forget_exposures("mcp:", 12).expect("forgotten");
    assert!(a.exposure("mcp:s").expect("read").is_some(), "a session in use stays");
    b.forget_exposures("mcp:", 13).expect("forgotten");
    assert_eq!(a.exposure("mcp:s").expect("read"), None);
    assert_eq!(a.exposure("agent:s").expect("read"), Some(vec!["three".to_owned()]));
    a.close_exposure("agent:s").expect("closed");
    assert_eq!(b.exposure("agent:s").expect("read"), None);
}

fn a_token_kept_by_one_server_opens_the_other_until_it_expires(fresh: Fresh) {
    let place = fresh();
    let [a, b] = servers(&place);
    a.keep_server_token("mcp", "hash", 10, 100).expect("kept");
    assert_eq!(b.server_token("mcp", "hash", 50).expect("read"), Some(100));
    assert_eq!(b.server_token("cli", "hash", 50).expect("read"), None);
    assert_eq!(b.server_token("mcp", "hash", 100).expect("read"), None);
    b.keep_server_token("mcp", "hash", 60, 80).expect("kept");
    assert_eq!(a.server_token("mcp", "hash", 90).expect("read"), Some(100), "never shortened");
}

fn the_waiting_devices_are_counted_together(fresh: Fresh) {
    let place = fresh();
    let servers = servers(&place);
    let asked = at_once(&servers, |server, at| {
        let secret = format!("s{at}");
        let asked = DeviceAsked {
            secret: &secret,
            code: None,
            kind: "terminal",
            name: "mac",
            approved_by: None,
            created: 1,
            expires: 100,
        };
        server.ask_device_within(&asked, 3).expect("asked")
    });
    assert_eq!(times(&asked, |asked| *asked), 3);
}

fn what_one_server_takes_back_is_gone_on_the_other(fresh: Fresh) {
    let place = fresh();
    let [a, b] = servers(&place);
    let ana = person("ana");
    a.ensure_user(&ana, 1).expect("user");
    a.open_session("t", &ana.user, 1, 1000).expect("session");
    a.set_roles(&ana.user, "assigned", &["admin".to_owned()]).expect("role");
    let group = a.create_named_group("Platform").expect("group");
    a.set_member(&group, &ana.user, domain::tenancy::GroupRole::Member).expect("member");
    a.grant("group:x", "group:y").expect("granted");
    assert!(b.session_user("t", 2).expect("read").is_some());
    assert_eq!((b.roles_of(&ana.user).expect("roles").len(), b.memberships_of(&ana.user).expect("groups").len()), (1, 1));
    a.close_sessions_of(&ana.user).expect("closed");
    a.set_roles(&ana.user, "assigned", &[]).expect("role");
    a.remove_member(&group, &ana.user).expect("removed");
    a.revoke("group:x", "group:y").expect("revoked");
    assert!(b.session_user("t", 2).expect("read").is_none());
    assert!(b.roles_of(&ana.user).expect("roles").is_empty() && b.memberships_of(&ana.user).expect("groups").is_empty());
    assert!(b.grantors_of("group:y").expect("grants").is_empty());
}

scenarios!(
    a_challenge_is_taken_by_one_server_only,
    the_tries_of_a_code_are_counted_together,
    a_right_code_opens_one_session_only,
    one_code_is_sent_when_every_server_is_asked,
    the_tries_of_a_login_are_counted_together,
    a_passkey_counter_is_used_once_and_never_goes_back,
    the_first_administrator_is_claimed_once,
    a_configured_administrator_with_a_password_closes_the_setup,
    a_preference_changed_by_every_server_loses_nothing,
    numbers_and_names_given_at_once_neither_repeat_nor_fail,
    roles_saved_at_once_end_as_one_of_the_lists,
    routing_saved_at_once_ends_as_one_of_the_books_and_is_read_whole,
    what_is_learned_about_a_connection_at_once_is_all_kept,
    connector_memory_counts_every_swap,
    what_a_session_read_is_seen_by_every_server,
    a_token_kept_by_one_server_opens_the_other_until_it_expires,
    the_waiting_devices_are_counted_together,
    what_one_server_takes_back_is_gone_on_the_other,
);
