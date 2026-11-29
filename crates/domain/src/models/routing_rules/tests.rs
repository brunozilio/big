use serde_json::json;

use super::*;
use crate::Language;

fn rule(id: &str, when: Vec<Condition>, uses: &[&str]) -> AiRule {
    AiRule {
        id: id.into(),
        name: format!("rule {id}"),
        when,
        uses: uses.iter().map(|entry| (*entry).to_owned()).collect(),
        model: None,
        spread: Spread::Order,
    }
}

fn book(rules: Vec<AiRule>) -> RoutingBook {
    RoutingBook { rules, ..RoutingBook::default() }
}

fn ana() -> Facts {
    Facts::default().with("person", &["ana"]).with("team", &["a", "b"]).with(ROLE, &["main"])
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

#[test]
fn every_matching_rule_adds_its_accounts_in_list_order_without_repeats() {
    let rules = vec![
        rule("mine", vec![Condition::new("person", &["ana"])], &["p:1", "p:2"]),
        rule("other", vec![Condition::new("person", &["bia"])], &["p:9"]),
        rule("team", vec![Condition::new("team", &["b", "z"])], &["p:2", "p:3"]),
        rule("all", Vec::new(), &["p:4", "p:1"]),
    ];
    let routing = routed(&book(rules), &ana(), &all_fine);
    assert_eq!(routing.accounts, ["p:1", "p:2", "p:3", "p:4"]);
    assert_eq!(routing.rule.as_deref(), Some("mine"));
    assert_eq!(routing.matched, ["rule mine", "rule team", "rule all"]);
}

#[test]
fn the_admin_s_order_is_the_priority_whatever_the_rule_names() {
    let rules =
        vec![rule("all", Vec::new(), &["p:org"]), rule("mine", vec![Condition::new("person", &["ana"])], &["p:mine"])];
    assert_eq!(routed(&book(rules), &ana(), &all_fine).accounts, ["p:org", "p:mine"]);
}

#[test]
fn every_condition_of_a_rule_must_hold_and_an_empty_when_matches_any_run() {
    let both = rule("both", vec![Condition::new("person", &["ana"]), Condition::new(ROLE, &["small"])], &["p:1"]);
    let rules = book(vec![both]);
    assert!(resolve(&rules, &ana(), &all_fine, &first_turn).is_none(), "ana's main run is not small");
    let small = ana().with(ROLE, &["small"]);
    assert_eq!(routed(&rules, &small, &all_fine).accounts, ["p:1"]);
    let nobody = Facts::default();
    assert!(resolve(&rules, &nobody, &all_fine, &first_turn).is_none(), "a missing fact never matches");
    assert!(resolve(&book(vec![rule("any", Vec::new(), &["p:1"])]), &nobody, &all_fine, &first_turn).is_some());
    assert!(resolve(&book(Vec::new()), &ana(), &all_fine, &first_turn).is_none());
}

#[test]
fn a_pool_expands_in_its_order_and_mixes_with_accounts() {
    let mut rules = book(vec![rule("r", Vec::new(), &["p:0", "pool:fast", "p:2"])]);
    rules.pools.push(Pool { id: "fast".into(), name: "Fast".into(), accounts: vec!["p:2".into(), "p:1".into()] });
    assert_eq!(routed(&rules, &ana(), &all_fine).accounts, ["p:0", "p:2", "p:1"]);
    assert_eq!(split_ref(&pool_ref("fast")), None);
    assert_eq!(split_ref(&account_ref("p", "a:b")), Some(("p", "a:b")));
}

#[test]
fn skipped_accounts_say_why_and_the_next_rule_takes_over() {
    let mut rules =
        book(vec![rule("first", Vec::new(), &["p:busy", "p:off"]), rule("next", Vec::new(), &["p:off", "p:ok"])]);
    rules.rules[0].model = Some("p:big".into());
    rules.rules[1].model = Some("p:mini".into());
    rules.accounts.push(AccountSetting { reference: "p:busy".into(), usage_cap: Some(80) });
    let check = |_: Option<&str>, account: &str| match account {
        "p:busy" => Standing { used: Some(85.0), ..Standing::default() },
        "p:off" => Standing { blocked: true, ..Standing::default() },
        _ => Standing::default(),
    };
    let routing = routed(&rules, &ana(), &check);
    assert_eq!(routing.accounts, ["p:ok"]);
    assert_eq!((routing.rule.as_deref(), routing.model.as_deref()), (Some("next"), Some("p:mini")));
    let skips: Vec<Skip> = routing.skipped.iter().map(|skipped| skipped.skip).collect();
    assert_eq!(skips, [Skip::Capped { used: 85.0, cap: 80 }, Skip::Blocked], "each account once");
}

#[test]
fn later_rules_are_checked_against_the_model_the_first_usable_rule_fixed() {
    let mut rules = book(vec![rule("first", Vec::new(), &["q:1"]), rule("next", Vec::new(), &["r:1"])]);
    rules.rules[0].model = Some("q:mini".into());
    rules.rules[1].model = Some("r:mini".into());
    let check = |model: Option<&str>, account: &str| Standing {
        elsewhere: model.and_then(|model| model.split(':').next()) != account.split(':').next(),
        ..Standing::default()
    };
    let routing = routed(&rules, &ana(), &check);
    assert_eq!((routing.accounts.clone(), routing.model.as_deref()), (vec!["q:1".to_owned()], Some("q:mini")));
    assert_eq!(routing.skipped[0].skip, Skip::Elsewhere);
}

#[test]
fn an_account_cap_only_applies_when_set_and_reached() {
    assert_eq!(Standing { used: Some(89.9), ..Standing::default() }.skip(Some(90)), None);
    assert_eq!(Standing { used: Some(99.0), ..Standing::default() }.skip(None), None, "no cap");
    assert_eq!(Standing::default().skip(Some(1)), None, "no window read");
    assert_eq!(
        Standing { used: Some(90.0), ..Standing::default() }.skip(Some(90)),
        Some(Skip::Capped { used: 90.0, cap: 90 })
    );
    assert_eq!(Standing { lapsed: true, used: Some(99.0), ..Standing::default() }.skip(Some(90)), Some(Skip::Lapsed));
}

#[test]
fn a_rotating_rule_starts_on_the_account_of_its_turn() {
    let mut rules = book(vec![rule("r", Vec::new(), &["p:1", "p:2", "p:3"]), rule("s", Vec::new(), &["p:4"])]);
    rules.rules[0].spread = Spread::Rotate;
    let first = |turn: u64| resolve(&rules, &ana(), &all_fine, &move |_| turn).expect("routed");
    assert_eq!(first(0).accounts, ["p:1", "p:2", "p:3", "p:4"]);
    assert_eq!(first(1).accounts, ["p:2", "p:3", "p:1", "p:4"]);
    assert_eq!(first(5).accounts, ["p:3", "p:1", "p:2", "p:4"]);
    assert_eq!(first(0).rotated, ["r"]);
}

#[test]
fn headroom_puts_the_account_with_most_capacity_left_first() {
    let mut rules = book(vec![rule("r", Vec::new(), &["p:hot", "p:key", "p:warm", "p:low-cap"])]);
    rules.rules[0].spread = Spread::Headroom;
    rules.accounts.push(AccountSetting { reference: "p:low-cap".into(), usage_cap: Some(50) });
    let check = |_: Option<&str>, account: &str| {
        let used = match account {
            "p:hot" => Some(80.0),
            "p:warm" => Some(30.0),
            "p:low-cap" => Some(5.0),
            _ => None,
        };
        Standing { used, ..Standing::default() }
    };
    assert_eq!(routed(&rules, &ana(), &check).accounts, ["p:key", "p:warm", "p:low-cap", "p:hot"]);
    let mut tie = book(vec![rule("t", Vec::new(), &["p:a", "p:b"])]);
    tie.rules[0].spread = Spread::Headroom;
    tie.accounts.push(AccountSetting { reference: "p:b".into(), usage_cap: Some(10) });
    assert_eq!(routed(&tie, &ana(), &all_fine).accounts, ["p:a", "p:b"], "no usage is full headroom, ties keep order");
}

#[test]
fn nothing_usable_refuses_naming_the_rules_and_each_account() {
    let rules = book(vec![rule("mine", Vec::new(), &["p:mine"]), rule("x", Vec::new(), &["p:other"])]);
    let lapsed = |_: Option<&str>, _: &str| Standing { lapsed: true, ..Standing::default() };
    let routing = routed(&rules, &ana(), &lapsed);
    assert!(routing.refused() && routing.rule.is_none());
    let said = refusal(&routing, Language::English, &|account| account.to_owned());
    assert!(said.contains("rule mine") && said.contains("rule x") && said.contains("p:other"), "{said}");
    assert!(said.contains("expired"), "{said}");
    let spanish = refusal(&routing, Language::Spanish, &|account| account.to_owned());
    assert!(spanish.contains("expiró"), "{spanish}");
}

#[test]
fn plan_usage_is_wanted_sooner_only_for_accounts_near_their_cap() {
    let mut rules = book(Vec::new());
    rules.accounts.push(AccountSetting { reference: "p:1".into(), usage_cap: Some(80) });
    rules.accounts.push(AccountSetting { reference: "p:2".into(), usage_cap: None });
    assert!(!rules.wants_fresh_usage(10.0, &|_| Some(69.0)));
    assert!(rules.wants_fresh_usage(10.0, &|account| (account == "p:1").then_some(70.0)));
    assert!(!rules.wants_fresh_usage(10.0, &|account| (account == "p:2").then_some(99.0)));
    assert!(rules.wants_fresh_usage(20.0, &|account| (account == "p:1").then_some(60.0)));
    assert!(!rules.wants_fresh_usage(5.0, &|account| (account == "p:1").then_some(70.0)));
}

fn known() -> Known {
    Known {
        accounts: vec!["p:1".into(), "p:2".into()],
        fields: vec![("person".into(), vec!["ana".into()]), (ROLE.into(), vec!["main".into(), "small".into()])],
    }
}

#[test]
fn a_book_naming_what_exists_is_valid() {
    let mut valid = book(vec![
        rule("a", vec![Condition::new("person", &["ana"]), Condition::new(ROLE, &["small"])], &["p:1", "pool:x"]),
        rule("b", Vec::new(), &["pool:x"]),
    ]);
    valid.rules[1].name = String::new();
    valid.pools.push(Pool { id: "x".into(), name: String::new(), accounts: vec!["p:2".into()] });
    valid.accounts.push(AccountSetting { reference: "p:1".into(), usage_cap: Some(100) });
    valid.accounts.push(AccountSetting { reference: "p:2".into(), usage_cap: None });
    assert_eq!(validate(&valid, &known()), Ok(()));
}

#[test]
fn a_book_naming_what_does_not_exist_is_refused() {
    let refused = |rules: RoutingBook| validate(&rules, &known()).err();
    assert_eq!(refused(book(vec![rule("x", Vec::new(), &[])])), Some(Invalid::NoUse("rule x".into())));
    assert!(matches!(refused(book(vec![rule("x", Vec::new(), &["p:9"])])), Some(Invalid::UnknownAccount(..))));
    assert!(matches!(refused(book(vec![rule("x", Vec::new(), &["pool:no"])])), Some(Invalid::UnknownPool(..))));
    let odd = rule("x", vec![Condition::new("planet", &["mars"])], &["p:1"]);
    assert!(matches!(refused(book(vec![odd])), Some(Invalid::UnknownField(..))));
    let giant = rule("x", vec![Condition::new(ROLE, &["giant"])], &["p:1"]);
    assert!(matches!(refused(book(vec![giant])), Some(Invalid::UnknownValue(..))));
    let same = book(vec![rule("x", Vec::new(), &["p:1"]), rule("x", Vec::new(), &["p:2"])]);
    assert_eq!(refused(same), Some(Invalid::SameId("x".into())));
    assert_eq!(refused(book(vec![rule(" ", Vec::new(), &["p:1"])])), Some(Invalid::NoId));
    for cap in [0, 101] {
        let mut capped = book(Vec::new());
        capped.accounts.push(AccountSetting { reference: "p:1".into(), usage_cap: Some(cap) });
        assert_eq!(refused(capped), Some(Invalid::Cap("p:1".into())), "{cap}");
    }
    let mut gone = book(Vec::new());
    gone.accounts.push(AccountSetting { reference: "p:9".into(), usage_cap: None });
    assert!(matches!(refused(gone), Some(Invalid::UnknownSetting(..))));
    let mut pools = book(Vec::new());
    pools.pools = vec![Pool { id: "x".into(), ..Pool::default() }, Pool { id: "x".into(), ..Pool::default() }];
    assert_eq!(refused(pools), Some(Invalid::SamePool("x".into())));
    let mut nested = book(Vec::new());
    nested.pools = vec![Pool { id: "x".into(), accounts: vec!["pool:y".into()], ..Pool::default() }];
    assert!(matches!(refused(nested), Some(Invalid::NestedPool(..))));
    let empty = rule("x", vec![Condition::new(ROLE, &[])], &["p:1"]);
    assert!(matches!(refused(book(vec![empty])), Some(Invalid::NoValues(..))));
    let mut hollow = book(vec![rule("x", Vec::new(), &["pool:e"])]);
    hollow.pools.push(Pool { id: "e".into(), ..Pool::default() });
    assert_eq!(validate(&hollow, &known()), Ok(()), "an empty pool may be saved");
    assert!(Invalid::Cap("x".into()).said().iter().all(|text| text.contains("100")));
}

#[test]
fn a_book_reads_and_writes_the_shape_the_screen_uses() {
    let text = json!({
        "rules": [{ "id": "r", "name": "", "when": [{ "field": "team", "values": ["a"] }], "use": ["pool:x"],
            "model": null, "spread": "headroom" }],
        "pools": [{ "id": "x", "name": "X", "accounts": ["p:1"] }],
        "accounts": [{ "ref": "p:1", "usageCap": null }],
    });
    let read: RoutingBook = serde_json::from_value(text.clone()).expect("book");
    assert_eq!(read.rules[0].spread, Spread::Headroom);
    assert_eq!(serde_json::to_value(&read).expect("json"), text);
    let bare: AiRule = serde_json::from_value(json!({ "id": "r", "use": ["p:1"] })).expect("defaults");
    assert_eq!((bare.spread, bare.when.len(), bare.model), (Spread::Order, 0, None));
}

#[test]
fn old_rules_become_conditions_and_their_caps_move_to_the_accounts() {
    let rows = vec![
        json!({ "id": "org", "name": "Org", "subjects": [{ "kind": "org" }], "role": null, "accounts": ["p:1"],
            "model": null, "spread": "order", "usageCap": 90, "fallsBack": false }),
        json!({ "id": "both", "name": "Both", "subjects": [{ "kind": "team", "id": "a" }, { "kind": "person", "id": "ana" }],
            "role": "small", "accounts": ["p:1", "p:2"], "model": "p:mini", "spread": "rotate", "usageCap": 70,
            "fallsBack": true }),
        json!({ "id": "team", "subjects": [{ "kind": "team", "id": "b" }], "accounts": ["p:3"] }),
    ];
    let mut accounts = vec![AccountSetting { reference: "p:3".into(), usage_cap: Some(50) }];
    let (rules, changed) = upgraded(rows, &mut accounts).expect("migrated");
    assert!(changed);
    let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(ids, ["both", "both-team", "team", "org"], "person before team before organization");
    assert_eq!(rules[0].when, [Condition::new("person", &["ana"]), Condition::new(ROLE, &["small"])]);
    assert_eq!(rules[1].when, [Condition::new("team", &["a"]), Condition::new(ROLE, &["small"])]);
    assert_eq!((rules[1].spread, rules[1].model.as_deref(), rules[1].uses.len()), (Spread::Rotate, Some("p:mini"), 2));
    assert!(rules[3].when.is_empty() && rules[3].uses == ["p:1"]);
    let cap =
        |reference: &str| accounts.iter().find(|setting| setting.reference == reference).and_then(|s| s.usage_cap);
    assert_eq!((cap("p:1"), cap("p:2"), cap("p:3")), (Some(70), Some(70), Some(50)), "the lowest cap wins");
    let fresh = vec![json!({ "id": "r", "when": [], "use": ["p:1"], "model": null, "spread": "order" })];
    let (rules, changed) = upgraded(fresh, &mut accounts).expect("read");
    assert!(!changed && rules[0].uses == ["p:1"]);
}
