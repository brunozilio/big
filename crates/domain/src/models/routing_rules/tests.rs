use serde_json::json;

use super::*;
use crate::Language;

const ROLE: &str = "role";

fn uses(entries: &[&str]) -> Vec<Use> {
    entries
        .iter()
        .map(|entry| match entry.strip_prefix('@') {
            Some(pool) => Use::pool(pool),
            None => Use::account(entry),
        })
        .collect()
}

fn rule(id: &str, when: Vec<Condition>, entries: &[&str]) -> AiRule {
    AiRule { id: id.into(), name: format!("rule {id}"), when, uses: uses(entries), model: None, spread: Spread::Order }
}

fn book(rules: Vec<AiRule>) -> RoutingBook {
    RoutingBook { rules, ..RoutingBook::default() }
}

fn ana() -> Facts {
    Facts::default().with("person", &["ana"]).with("group", &["a", "b"]).with(ROLE, &["main"])
}

fn all_fine(_: Option<&str>, _: &str) -> Standing {
    Standing::default()
}

fn first_turn(_: &str) -> u64 {
    0
}

fn routed(book: &RoutingBook, facts: &Facts, check: &Check<'_>) -> Routing {
    resolve(book, facts, check, &first_turn).expect("a rule matched")
}

fn used(percent: f64) -> Standing {
    Standing { windows: vec![Window::new("w", "W", percent)], ..Standing::default() }
}

#[test]
fn every_matching_rule_adds_its_accounts_in_list_order_without_repeats() {
    let rules = vec![
        rule("mine", vec![Condition::new("person", &["ana"])], &["a1", "a2"]),
        rule("other", vec![Condition::new("person", &["bia"])], &["a9"]),
        rule("group", vec![Condition::new("group", &["b", "z"])], &["a2", "a3"]),
        rule("all", Vec::new(), &["a4", "a1"]),
    ];
    let routing = routed(&book(rules), &ana(), &all_fine);
    assert_eq!(routing.accounts, ["a1", "a2", "a3", "a4"]);
    assert_eq!(routing.rule.as_deref(), Some("mine"));
    assert_eq!(routing.matched, ["rule mine", "rule group", "rule all"]);
}

#[test]
fn the_admin_s_order_is_the_priority_whatever_the_rule_names() {
    let rules =
        vec![rule("all", Vec::new(), &["org"]), rule("mine", vec![Condition::new("person", &["ana"])], &["mine"])];
    assert_eq!(routed(&book(rules), &ana(), &all_fine).accounts, ["org", "mine"]);
}

#[test]
fn every_condition_of_a_rule_must_hold_and_an_empty_when_matches_any_run() {
    let both = rule("both", vec![Condition::new("person", &["ana"]), Condition::new(ROLE, &["small"])], &["a1"]);
    let rules = book(vec![both]);
    assert!(resolve(&rules, &ana(), &all_fine, &first_turn).is_none(), "ana's main run is not small");
    let small = ana().with(ROLE, &["small"]);
    assert_eq!(routed(&rules, &small, &all_fine).accounts, ["a1"]);
    let nobody = Facts::default();
    assert!(resolve(&rules, &nobody, &all_fine, &first_turn).is_none(), "a missing fact never matches");
    assert!(resolve(&book(vec![rule("any", Vec::new(), &["a1"])]), &nobody, &all_fine, &first_turn).is_some());
    assert!(resolve(&book(Vec::new()), &ana(), &all_fine, &first_turn).is_none());
}

#[test]
fn a_pool_expands_in_its_order_and_mixes_with_accounts() {
    let mut rules = book(vec![rule("r", Vec::new(), &["a0", "@fast", "a2", "@gone"])]);
    rules.pools.push(Pool { id: "fast".into(), name: "Fast".into(), accounts: vec!["a2".into(), "a1".into()] });
    assert_eq!(routed(&rules, &ana(), &all_fine).accounts, ["a0", "a2", "a1"]);
}

#[test]
fn skipped_accounts_say_why_and_the_next_rule_takes_over() {
    let mut rules = book(vec![rule("first", Vec::new(), &["busy", "off"]), rule("next", Vec::new(), &["off", "ok"])]);
    rules.rules[0].model = Some("big".into());
    rules.rules[1].model = Some("mini".into());
    rules.rules[0].uses[0].cap = Some(80);
    let check = |_: Option<&str>, account: &str| match account {
        "busy" => used(85.0),
        "off" => Standing { blocked: true, ..Standing::default() },
        _ => Standing::default(),
    };
    let routing = routed(&rules, &ana(), &check);
    assert_eq!(routing.accounts, ["ok"]);
    assert_eq!((routing.rule.as_deref(), routing.model.as_deref()), (Some("next"), Some("mini")));
    let skips: Vec<Skip> = routing.skipped.iter().map(|skipped| skipped.skip).collect();
    assert_eq!(skips, [Skip::Capped { used: 85.0, cap: 80 }, Skip::Blocked], "each account once");
}

#[test]
fn each_rule_s_accounts_are_checked_against_that_rule_s_own_model_and_keep_it() {
    let mut rules = book(vec![
        rule("first", Vec::new(), &["q:1"]),
        rule("next", Vec::new(), &["r:1", "q:2"]),
        rule("bare", Vec::new(), &["s:1"]),
    ]);
    rules.rules[0].model = Some("q:mini".into());
    rules.rules[1].model = Some("r:mini".into());
    let check = |model: Option<&str>, account: &str| Standing {
        elsewhere: model.is_some_and(|model| model.split(':').next() != account.split(':').next()),
        ..Standing::default()
    };
    let routing = routed(&rules, &ana(), &check);
    assert_eq!(routing.accounts, ["q:1", "r:1", "s:1"]);
    assert_eq!((routing.rule.as_deref(), routing.model.as_deref()), (Some("first"), Some("q:mini")));
    let picks: Vec<(&str, &str, Option<&str>)> = routing
        .picks
        .iter()
        .map(|pick| (pick.account.as_str(), pick.rule.as_str(), pick.model.as_deref()))
        .collect();
    assert_eq!(picks, [("q:1", "first", Some("q:mini")), ("r:1", "next", Some("r:mini")), ("s:1", "bare", None)]);
    assert_eq!((routing.skipped[0].account.as_str(), routing.skipped[0].skip), ("q:2", Skip::Elsewhere));
}

#[test]
fn an_account_cap_only_applies_when_set_and_reached() {
    assert_eq!(used(89.9).skip(Some(90), None), None);
    assert_eq!(used(99.0).skip(None, None), None, "no cap");
    assert_eq!(Standing::default().skip(Some(1), None), None, "no window read");
    assert_eq!(used(90.0).skip(Some(90), None), Some(Skip::Capped { used: 90.0, cap: 90 }));
    assert_eq!(Standing { lapsed: true, ..used(99.0) }.skip(Some(90), None), Some(Skip::Lapsed));
}

#[test]
fn the_cap_reads_the_chosen_window_or_the_busiest_one() {
    let two = Standing {
        windows: vec![Window::new("short", "Short", 95.0), Window::new("long", "Long", 40.0)],
        ..Standing::default()
    };
    assert_eq!(two.skip(Some(80), None), Some(Skip::Capped { used: 95.0, cap: 80 }), "busiest when none is chosen");
    assert_eq!(two.skip(Some(80), Some("long")), None);
    assert_eq!(two.headroom(Some(80), Some("long")), 40.0);
    assert_eq!(two.used(Some("missing")), Some(95.0), "a window no longer reported falls back to the busiest");
    let mut rules = book(vec![rule("r", Vec::new(), &["x", "y"])]);
    rules.rules[0].spread = Spread::Headroom;
    rules.rules[0].uses[0].window = Some("long".into());
    let check = |_: Option<&str>, account: &str| if account == "x" { two.clone() } else { used(50.0) };
    assert_eq!(routed(&rules, &ana(), &check).accounts, ["x", "y"], "x has 60 left on its chosen window");
}

#[test]
fn a_rotating_rule_starts_on_the_account_of_its_turn() {
    let mut rules = book(vec![rule("r", Vec::new(), &["a1", "a2", "a3"]), rule("s", Vec::new(), &["a4"])]);
    rules.rules[0].spread = Spread::Rotate;
    let first = |turn: u64| resolve(&rules, &ana(), &all_fine, &move |_| turn).expect("routed");
    assert_eq!(first(0).accounts, ["a1", "a2", "a3", "a4"]);
    assert_eq!(first(1).accounts, ["a2", "a3", "a1", "a4"]);
    assert_eq!(first(5).accounts, ["a3", "a1", "a2", "a4"]);
    assert_eq!(first(0).rotated, ["r"]);
}

#[test]
fn headroom_puts_the_account_with_most_capacity_left_first() {
    let mut rules = book(vec![rule("r", Vec::new(), &["hot", "key", "warm", "low-cap"])]);
    rules.rules[0].spread = Spread::Headroom;
    rules.rules[0].uses[3].cap = Some(50);
    let check = |_: Option<&str>, account: &str| match account {
        "hot" => used(80.0),
        "warm" => used(30.0),
        "low-cap" => used(5.0),
        _ => Standing::default(),
    };
    assert_eq!(routed(&rules, &ana(), &check).accounts, ["key", "warm", "low-cap", "hot"]);
    let mut tie = book(vec![rule("t", Vec::new(), &["a", "b"])]);
    tie.rules[0].spread = Spread::Headroom;
    tie.rules[0].uses[1].cap = Some(10);
    assert_eq!(routed(&tie, &ana(), &all_fine).accounts, ["a", "b"], "no usage is full headroom, ties keep order");
}

#[test]
fn nothing_usable_refuses_naming_the_rules_and_each_account() {
    let rules = book(vec![rule("mine", Vec::new(), &["mine"]), rule("x", Vec::new(), &["other"])]);
    let lapsed = |_: Option<&str>, _: &str| Standing { lapsed: true, ..Standing::default() };
    let routing = routed(&rules, &ana(), &lapsed);
    assert!(routing.refused() && routing.rule.is_none());
    let said = refusal(&routing, Language::English, &|account| account.to_owned());
    assert!(said.contains("rule mine") && said.contains("rule x") && said.contains("other"), "{said}");
    assert!(said.contains("expired"), "{said}");
    let spanish = refusal(&routing, Language::Spanish, &|account| account.to_owned());
    assert!(spanish.contains("expiró"), "{spanish}");
}

#[test]
fn plan_usage_is_wanted_sooner_only_for_accounts_near_their_cap_on_their_window() {
    let mut rules = book(vec![rule("r", Vec::new(), &["@x", "a2"])]);
    rules.pools.push(Pool { id: "x".into(), name: String::new(), accounts: vec!["a1".into()] });
    rules.rules[0].uses[0] = Use::pool("x").limited(Some(80), Some("w"));
    assert!(!rules.wants_fresh_usage(10.0, &|_, _| Some(69.0)));
    assert!(rules.wants_fresh_usage(10.0, &|account, window| (account == "a1" && window == Some("w")).then_some(70.0)));
    assert!(!rules.wants_fresh_usage(10.0, &|account, _| (account == "a2").then_some(99.0)));
    assert!(rules.wants_fresh_usage(20.0, &|account, _| (account == "a1").then_some(60.0)));
    assert!(!rules.wants_fresh_usage(5.0, &|account, _| (account == "a1").then_some(70.0)));
}

fn known() -> Known {
    Known {
        accounts: vec!["a1".into(), "a2".into()],
        fields: vec![("person".into(), vec!["ana".into()]), (ROLE.into(), vec!["main".into(), "small".into()])],
    }
}

#[test]
fn a_book_naming_what_exists_is_valid() {
    let mut valid = book(vec![
        rule("a", vec![Condition::new("person", &["ana"]), Condition::new(ROLE, &["small"])], &["a1", "@x"]),
        rule("b", Vec::new(), &["@x"]),
    ]);
    valid.rules[1].name = String::new();
    valid.pools.push(Pool { id: "x".into(), name: String::new(), accounts: vec!["a2".into()] });
    valid.rules[0].uses[0] = Use::account("a1").limited(Some(100), Some("any"));
    assert_eq!(validate(&valid, &known()), Ok(()));
}

#[test]
fn a_book_naming_what_does_not_exist_is_refused() {
    let refused = |rules: RoutingBook| validate(&rules, &known()).err();
    assert_eq!(refused(book(vec![rule("x", Vec::new(), &[])])), Some(Invalid::NoUse("rule x".into())));
    assert!(matches!(refused(book(vec![rule("x", Vec::new(), &["a9"])])), Some(Invalid::UnknownAccount(..))));
    assert!(matches!(refused(book(vec![rule("x", Vec::new(), &["@no"])])), Some(Invalid::UnknownPool(..))));
    let odd = rule("x", vec![Condition::new("planet", &["mars"])], &["a1"]);
    assert!(matches!(refused(book(vec![odd])), Some(Invalid::UnknownField(..))));
    let giant = rule("x", vec![Condition::new(ROLE, &["giant"])], &["a1"]);
    assert!(matches!(refused(book(vec![giant])), Some(Invalid::UnknownValue(..))));
    let same = book(vec![rule("x", Vec::new(), &["a1"]), rule("x", Vec::new(), &["a2"])]);
    assert_eq!(refused(same), Some(Invalid::SameId("x".into())));
    assert_eq!(refused(book(vec![rule(" ", Vec::new(), &["a1"])])), Some(Invalid::NoId));
    for cap in [0, 101] {
        let mut capped = book(vec![rule("x", Vec::new(), &["a1"])]);
        capped.rules[0].uses[0].cap = Some(cap);
        assert_eq!(refused(capped), Some(Invalid::Cap("rule x".into())), "{cap}");
    }
    let mut pools = book(Vec::new());
    pools.pools = vec![Pool { id: "x".into(), ..Pool::default() }, Pool { id: "x".into(), ..Pool::default() }];
    assert_eq!(refused(pools), Some(Invalid::SamePool("x".into())));
    let mut stranger = book(Vec::new());
    stranger.pools = vec![Pool { id: "x".into(), accounts: vec!["a9".into()], ..Pool::default() }];
    assert!(matches!(refused(stranger), Some(Invalid::UnknownAccount(..))));
    let empty = rule("x", vec![Condition::new(ROLE, &[])], &["a1"]);
    assert!(matches!(refused(book(vec![empty])), Some(Invalid::NoValues(..))));
    let mut hollow = book(vec![rule("x", Vec::new(), &["@e"])]);
    hollow.pools.push(Pool { id: "e".into(), ..Pool::default() });
    assert_eq!(validate(&hollow, &known()), Ok(()), "an empty pool may be saved");
    assert!(Invalid::Cap("x".into()).said().iter().all(|text| text.contains("100")));
}

#[test]
fn a_book_reads_and_writes_structured_references() {
    let text = json!({
        "rules": [{ "id": "r", "name": "", "when": [{ "field": "group", "values": ["a"] }],
            "use": [{ "pool": "x", "cap": 80 }, { "account": "pool:odd" }], "model": null, "spread": "headroom" }],
        "pools": [{ "id": "x", "name": "X", "accounts": ["a1"] }],
    });
    let read: RoutingBook = serde_json::from_value(text.clone()).expect("book");
    assert_eq!(read.rules[0].uses, [Use::pool("x").limited(Some(80), None), Use::account("pool:odd")], "no word is reserved");
    assert_eq!(serde_json::to_value(&read).expect("json"), text);
    let bare: AiRule = serde_json::from_value(json!({ "id": "r", "use": [{ "account": "a1" }] })).expect("defaults");
    assert_eq!((bare.spread, bare.when.len(), bare.model), (Spread::Order, 0, None));
    let keys: Vec<&str> = Spread::ALL.iter().map(|spread| spread.key()).collect();
    for (spread, key) in Spread::ALL.iter().zip(&keys) {
        assert_eq!(serde_json::to_value(spread).expect("key"), json!(key));
        assert!(!spread_said(*spread, Language::Portuguese).is_empty());
    }
}

fn upgrade() -> Upgrade {
    Upgrade {
        person: "who".into(),
        group: "group".into(),
        role: "tier".into(),
        former: vec![("p:1".into(), "id-1".into()), ("p:2".into(), "id-2".into()), ("p:3".into(), "id-3".into())],
    }
}

fn row(value: serde_json::Value) -> Vec<serde_json::Value> {
    vec![value]
}

#[test]
fn old_rules_become_conditions_on_the_fields_that_read_them_and_caps_stay_with_the_accounts_they_use() {
    let rows = vec![
        json!({ "id": "org", "name": "Org", "subjects": [{ "kind": "org" }], "role": null, "accounts": ["p:1"],
            "model": null, "spread": "order", "usageCap": 90, "fallsBack": false }),
        json!({ "id": "both", "name": "Both", "subjects": [{ "kind": "team", "id": "a" }, { "kind": "person", "id": "ana" }],
            "role": "small", "accounts": ["p:1", "p:2"], "model": "p:mini", "spread": "rotate", "usageCap": 70,
            "fallsBack": true }),
        json!({ "id": "crew", "subjects": [{ "kind": "team", "id": "b" }], "accounts": ["p:3"] }),
    ];
    let accounts = row(json!({ "ref": "p:3", "usageCap": 50 }));
    let Upgraded { book, changed, .. } = upgraded(rows, Vec::new(), accounts, &upgrade()).expect("migrated");
    assert!(changed);
    let rules = &book.rules;
    let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(ids, ["both", "both-group", "crew", "org"], "person before group before organization");
    assert_eq!(rules[0].when, [Condition::new("who", &["ana"]), Condition::new("tier", &["small"])]);
    assert_eq!(rules[1].when, [Condition::new("group", &["a"]), Condition::new("tier", &["small"])]);
    assert_eq!((rules[1].spread, rules[1].model.as_deref()), (Spread::Rotate, Some("p:mini")));
    let at = |id: &str, cap: u32| Use::account(id).limited(Some(cap), None);
    assert_eq!(rules[1].uses, [at("id-1", 70), at("id-2", 70)]);
    assert_eq!(rules[2].uses, [at("id-3", 50)], "the lowest cap wins");
    assert!(rules[3].when.is_empty() && rules[3].uses == [at("id-1", 70)]);
    let fallback = upgraded(
        row(json!({ "id": "t", "subjects": [{ "kind": "team", "id": "b" }], "role": "x", "accounts": [] })),
        Vec::new(),
        Vec::new(),
        &Upgrade::default(),
    )
    .expect("kept");
    let fields: Vec<&str> = fallback.book.rules[0].when.iter().map(|condition| condition.field.as_str()).collect();
    assert_eq!(fields, ["group", "role"], "with no field declared the condition goes to the group field");
}

#[test]
fn string_references_become_structured_ones_once_and_fresh_rows_stay_as_they_are() {
    let rules = row(
        json!({ "id": "r", "name": "", "when": [], "use": ["p:2", "pool:x", "p:gone"], "model": null, "spread": "order" }),
    );
    let pools = row(json!({ "id": "x", "name": "X", "accounts": ["p:1", "id-3"] }));
    let accounts = vec![json!({ "ref": "p:1", "usageCap": 60 }), json!({ "account": "id-1", "usageCap": 10 })];
    let Upgraded { book, changed, dropped } = upgraded(rules, pools, accounts, &upgrade()).expect("migrated");
    assert!(changed && dropped.is_empty());
    let sixty = Use::account("id-1").limited(Some(60), None);
    let uses = [Use::account("id-2"), sixty, Use::account("id-3"), Use::account("p:gone")];
    assert_eq!(book.rules[0].uses, uses, "the pool whose accounts had limits of their own becomes its accounts");
    assert_eq!(book.pools[0].accounts, ["id-1", "id-3"]);
    let json = |value: &AiRule| serde_json::to_value(value).expect("rule");
    let rules = book.rules.iter().map(json).collect();
    let pools = book.pools.iter().map(|pool| serde_json::to_value(pool).expect("pool")).collect();
    let again = upgraded(rules, pools, Vec::new(), &upgrade()).expect("read");
    assert!(!again.changed);
    assert_eq!(again.book, book);
}

#[test]
fn a_limit_saved_on_an_account_moves_to_each_rule_that_uses_it_and_the_rest_is_told() {
    let used = json!({ "id": "r", "name": "", "when": [], "use": [{ "account": "a" }, { "pool": "x" }, { "account": "b", "cap": 5 }], "model": null, "spread": "order" });
    let pools = row(json!({ "id": "x", "name": "X", "accounts": ["c"] }));
    let accounts = vec![
        json!({ "account": "a", "usageCap": 80, "window": "w" }),
        json!({ "account": "b", "usageCap": 70 }),
        json!({ "account": "unused", "usageCap": 60 }),
        json!({ "account": "plain", "usageCap": null }),
    ];
    let moved = upgraded(row(used), pools, accounts, &Upgrade::default()).expect("moved");
    let uses = [Use::account("a").limited(Some(80), Some("w")), Use::pool("x"), Use::account("b").limited(Some(5), None)];
    assert_eq!(moved.book.rules[0].uses, uses);
    assert_eq!((moved.changed, moved.dropped), (true, vec!["unused".to_owned()]));
}

#[test]
fn a_limit_counts_only_in_its_own_rule() {
    let mut rules = book(vec![rule("first", Vec::new(), &["a1", "a2"]), rule("next", Vec::new(), &["a1"])]);
    rules.rules[0].uses[0].cap = Some(80);
    let routing = routed(&rules, &ana(), &|_, account| if account == "a1" { used(85.0) } else { used(10.0) });
    assert_eq!(routing.accounts, ["a2", "a1"], "the next rule still uses the account past the first one's limit");
    assert!(routing.skipped.is_empty());
    let picked: Vec<&str> = routing.picks.iter().map(|pick| pick.rule.as_str()).collect();
    assert_eq!(picked, ["first", "next"]);
}
