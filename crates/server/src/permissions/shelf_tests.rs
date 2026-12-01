use domain::permission::{Behavior, Grant, Manual, Within};
use serde_json::json;

use super::super::store::{Fallback, problem, seeded};
use super::*;
use crate::two_servers::{self, Place};

const NOW: u64 = 1_800_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1000;

fn shelves(place: &Place) -> [StoredShelf; 2] {
    let clock: Arc<dyn Clock> = Arc::new(Manual::at(NOW));
    place.servers.clone().map(|store| StoredShelf::new(store, Arc::clone(&clock)))
}

fn command(text: &str) -> Grant {
    Grant::Command(text.to_owned())
}

fn allow(shelf: &StoredShelf, rule: Rule) {
    let mut rule = Some(rule);
    shelf.change(false, &mut |kept| {
        kept.consented(rule.take().expect("once"));
        true
    });
}

fn revoke(shelf: &StoredShelf, rule: &Rule) {
    shelf.change(false, &mut |kept| kept.revoke(rule));
}

fn a_revoked_grant_is_gone_everywhere_and_stays_gone(place: &Place) {
    let [a, b] = shelves(place);
    let (make, npm) = (Rule::from(command("make")), Rule::from(command("npm test")));
    allow(&a, make.clone());
    assert!(b.everything().has(&make.grant), "seen before anything else happened on b");
    revoke(&a, &make);
    assert!(!b.everything().has(&make.grant), "no call in between");
    allow(&b, npm.clone());
    for shelf in [&a, &b] {
        let now = shelf.everything();
        assert!(now.has(&npm.grant) && !now.has(&make.grant), "{now:?}");
    }
    allow(&a, make.clone());
    revoke(&b, &make);
    assert!(!a.everything().has(&make.grant), "the list is back to a former text");
}

fn grants_given_at_once_are_all_kept(place: &Place) {
    let shelves = shelves(place);
    std::thread::scope(|scope| {
        for at in 0..16 {
            let shelf = &shelves[at % 2];
            scope.spawn(move || allow(shelf, Rule::from(command(&format!("tool{at}")))));
        }
    });
    for shelf in &shelves {
        assert_eq!(shelf.everything().rules().len(), 16);
    }
}

fn the_defaults_do_not_come_back_with_the_next_server(place: &Place) {
    let [first, second] = &place.servers;
    let given = seeded(first, NOW).allowed;
    let gone = given.rules().first().expect("a default").clone();
    let [a, b] = shelves(place);
    assert!(b.everything().has(&gone.grant));
    revoke(&a, &gone);
    assert!(!seeded(second, NOW).allowed.has(&gone.grant));
    assert!(!a.everything().has(&gone.grant) && !b.everything().has(&gone.grant));
}

fn a_list_nobody_can_read_allows_nothing(place: &Place) {
    let [a, _] = shelves(place);
    allow(&a, Rule::from(command("make")));
    allow(&a, Rule::new(command("git push"), Behavior::Deny));
    assert!(a.everything().has(&command("make")));
    let broken = place.servers[0].database().write(|conn| conn.batch("DROP TABLE preferences"));
    broken.expect("dropped");
    let left = a.everything();
    assert!(!left.has(&command("make")) && left.has(&command("git push")));
    let fresh = StoredShelf::new(Arc::clone(&place.servers[0]), Arc::new(Manual::at(NOW)));
    assert_eq!(fresh.everything(), closed());
}

fn a_broken_list_is_only_replaced_by_a_save(place: &Place) {
    let [a, b] = shelves(place);
    place.servers[0].set_preference(KEY, &json!("broken")).expect("broken");
    assert_eq!(a.everything(), closed());
    assert_eq!(problem().and_then(|problem| problem.fallback), Some(Fallback::Closed));
    allow(&b, Rule::from(command("make")));
    assert_eq!(place.servers[0].preference(KEY).expect("read"), Some(json!("broken")));
    let mended = b.change(true, &mut |kept| {
        *kept = Allowed::of([Rule::from(command("make"))]);
        true
    });
    assert!(mended.is_some_and(|mended| mended.has(&command("make"))));
    assert!(a.everything().has(&command("make")), "mended on the other server too");
}

fn on_sqlite(check: fn(&Place)) {
    check(&two_servers::sqlite());
}

fn on_postgres(check: fn(&Place)) {
    if let Some(place) = two_servers::postgres() {
        check(&place);
    }
}

macro_rules! cases {
    ($($name:ident),+ $(,)?) => {
        $(
            mod $name {
                #[test]
                fn on_sqlite() {
                    super::on_sqlite(super::$name);
                }

                #[test]
                #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
                fn on_postgres() {
                    super::on_postgres(super::$name);
                }
            }
        )+
    };
}

cases!(
    a_revoked_grant_is_gone_everywhere_and_stays_gone,
    grants_given_at_once_are_all_kept,
    the_defaults_do_not_come_back_with_the_next_server,
    a_list_nobody_can_read_allows_nothing,
    a_broken_list_is_only_replaced_by_a_save,
);

fn for_a_session() -> Rule {
    Rule { scope: Some(Within::Session("s1".into())), ..Rule::from(command("make")) }
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_grant_for_a_session_is_listed_and_revoked_on_any_server_and_ends() {
    let Some(place) = two_servers::postgres() else { return };
    let [a, b] = shelves(&place);
    allow(&a, for_a_session());
    let seen = b.everything();
    assert_eq!(seen.rules().first().and_then(|rule| rule.expires_at), Some(NOW + DAY));
    assert!(!seen.live(NOW, &domain::permission::Reach::session("s2")).has(&command("make")));
    assert!(seen.live(NOW, &domain::permission::Reach::session("s1")).has(&command("make")));
    revoke(&b, &for_a_session());
    assert!(a.everything().rules().is_empty());
}

#[test]
fn on_a_local_file_a_grant_for_a_session_ends_with_the_app() {
    let place = two_servers::sqlite();
    let [a, b] = shelves(&place);
    allow(&a, for_a_session());
    allow(&a, Rule::from(command("npm test")));
    assert_eq!(a.everything().rules().len(), 2);
    assert_eq!(b.everything().rules().len(), 1);
    revoke(&a, &for_a_session());
    assert_eq!(a.everything().rules().len(), 1);
}
