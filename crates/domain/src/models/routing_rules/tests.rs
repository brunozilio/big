use super::*;
use crate::Language;

fn rule(id: &str, subjects: Vec<Subject>, accounts: &[&str]) -> AiRule {
    AiRule {
        id: id.into(),
        name: format!("rule {id}"),
        subjects,
        role: None,
        accounts: accounts.iter().map(|account| (*account).to_owned()).collect(),
        model: None,
        spread: Spread::Order,
        usage_cap: DEFAULT_CAP,
        falls_back: false,
    }
}

fn ana_in(teams: &[&str]) -> Who {
    Who { person: Some("ana".into()), teams: teams.iter().map(|team| (*team).to_owned()).collect() }
}

fn all_fine(_: Option<&str>, _: &str) -> Standing {
    Standing::default()
}

#[test]
fn a_person_rule_beats_a_team_rule_which_beats_the_organization_rule() {
    let rules = vec![
        rule("org", vec![Subject::org()], &["p:o"]),
        rule("team", vec![Subject::team("a")], &["p:t"]),
        rule("ana", vec![Subject::person("ana")], &["p:a"]),
    ];
    assert_eq!(winner(&rules, &ana_in(&["a"]), Some("main")).map(|r| r.id.as_str()), Some("ana"));
    let bia = Who { person: Some("bia".into()), teams: vec!["a".into()] };
    assert_eq!(winner(&rules, &bia, Some("main")).map(|r| r.id.as_str()), Some("team"));
    let caio = Who { person: Some("caio".into()), teams: Vec::new() };
    assert_eq!(winner(&rules, &caio, Some("main")).map(|r| r.id.as_str()), Some("org"));
}

#[test]
fn a_person_in_two_teams_gets_the_rule_higher_in_the_list() {
    let rules = vec![rule("b", vec![Subject::team("b")], &["p:b"]), rule("a", vec![Subject::team("a")], &["p:a"])];
    assert_eq!(winner(&rules, &ana_in(&["a", "b"]), None).map(|r| r.id.as_str()), Some("b"));
}

#[test]
fn a_role_rule_serves_only_its_role_and_an_every_role_rule_serves_all() {
    let mut small = rule("small", vec![Subject::org()], &["p:s"]);
    small.role = Some("small".into());
    let rules = vec![small, rule("all", vec![Subject::team("a")], &["p:a"])];
    let who = ana_in(&["a"]);
    assert_eq!(winner(&rules, &who, Some("small")).map(|r| r.id.as_str()), Some("all"), "team beats org");
    let outsider = Who::default();
    assert_eq!(winner(&rules, &outsider, Some("small")).map(|r| r.id.as_str()), Some("small"));
    assert_eq!(winner(&rules, &outsider, Some("plan")), None);
}

#[test]
fn no_rule_for_the_person_leaves_the_run_as_it_was() {
    let rules = vec![rule("team", vec![Subject::team("z")], &["p:z"])];
    assert!(resolve(&rules, &ana_in(&[]), Some("main"), &all_fine, 0).is_none());
    assert!(resolve(&[], &ana_in(&[]), Some("main"), &all_fine, 0).is_none());
}

#[test]
fn accounts_are_tried_in_order_and_skipped_ones_say_why() {
    let rules = vec![rule("r", vec![Subject::org()], &["p:busy", "p:off", "p:ok", "p:key"])];
    let check = |_: Option<&str>, account: &str| match account {
        "p:busy" => Standing { used: Some(95.0), ..Standing::default() },
        "p:off" => Standing { blocked: true, ..Standing::default() },
        _ => Standing::default(),
    };
    let routing = resolve(&rules, &Who::default(), Some("main"), &check, 0).expect("routed");
    assert_eq!(routing.accounts, ["p:ok", "p:key"]);
    assert_eq!(routing.rule.as_deref(), Some("r"));
    let skips: Vec<Skip> = routing.skipped.iter().map(|skipped| skipped.skip).collect();
    assert_eq!(skips, [Skip::Capped { used: 95.0, cap: 90 }, Skip::Blocked]);
}

#[test]
fn an_account_under_the_cap_or_without_a_window_is_used() {
    assert_eq!(Standing { used: Some(89.9), ..Standing::default() }.skip(90), None);
    assert_eq!(Standing::default().skip(1), None);
    assert!(Standing { lapsed: true, used: Some(99.0), ..Standing::default() }.skip(90) == Some(Skip::Lapsed));
}

#[test]
fn a_rotating_rule_starts_each_run_on_the_next_account() {
    let mut spread_rule = rule("r", vec![Subject::org()], &["p:1", "p:2", "p:3"]);
    spread_rule.spread = Spread::Rotate;
    let rules = vec![spread_rule];
    let first = |turn| resolve(&rules, &Who::default(), None, &all_fine, turn).expect("routed").accounts;
    assert_eq!(first(0), ["p:1", "p:2", "p:3"]);
    assert_eq!(first(1), ["p:2", "p:3", "p:1"]);
    assert_eq!(first(5), ["p:3", "p:1", "p:2"]);
}

#[test]
fn a_rule_that_falls_back_continues_with_the_organization_rule() {
    let mut own = rule("ana", vec![Subject::person("ana")], &["p:mine"]);
    own.falls_back = true;
    let mut org = rule("org", vec![Subject::org()], &["p:org"]);
    org.model = Some("p:big".into());
    let rules = vec![own.clone(), org.clone()];
    let none_mine = |_: Option<&str>, account: &str| Standing { lapsed: account == "p:mine", ..Standing::default() };
    let routing = resolve(&rules, &ana_in(&[]), Some("main"), &none_mine, 0).expect("routed");
    assert_eq!((routing.rule.as_deref(), routing.accounts.clone()), (Some("org"), vec!["p:org".to_owned()]));
    assert_eq!(routing.model.as_deref(), Some("p:big"), "the organization rule's own model");
    assert_eq!(routing.winner, "ana", "the rule that won is still the person's");
    let routing = resolve(&rules, &ana_in(&[]), Some("main"), &all_fine, 0).expect("routed");
    assert_eq!(routing.accounts, ["p:mine", "p:org"], "the organization's accounts hand over after the own ones");
    own.falls_back = false;
    let routing = resolve(&[own, org], &ana_in(&[]), Some("main"), &none_mine, 0).expect("routed");
    assert!(routing.refused());
    let said = refusal(&routing, Language::English, &|account| account.to_owned());
    assert!(said.contains("rule ana") && said.contains("p:mine") && said.contains("expired"), "{said}");
}

#[test]
fn the_check_sees_the_model_the_rule_names() {
    let mut own = rule("r", vec![Subject::org()], &["q:1"]);
    own.model = Some("q:mini".into());
    let check = |model: Option<&str>, _: &str| Standing { elsewhere: model != Some("q:mini"), ..Standing::default() };
    let routing = resolve(&[own], &Who::default(), Some("small"), &check, 0).expect("routed");
    assert_eq!(routing.accounts, ["q:1"]);
}

fn known() -> Known {
    Known {
        accounts: vec!["p:1".into(), "p:2".into()],
        roles: vec!["main".into(), "small".into()],
        people: vec!["ana".into()],
        teams: vec!["a".into()],
    }
}

#[test]
fn rules_naming_what_exists_are_valid() {
    let mut small = rule("s", vec![Subject::org()], &["p:2"]);
    small.role = Some("small".into());
    let rules = vec![
        rule("a", vec![Subject::person("ana"), Subject::team("a")], &["p:1"]),
        rule("o", vec![Subject::org()], &["p:1"]),
        small,
    ];
    assert_eq!(validate(&rules, &known(), "every role"), Ok(()));
}

#[test]
fn a_rule_naming_what_does_not_exist_is_refused() {
    let refused = |rule: AiRule| validate(&[rule], &known(), "every role").err();
    assert_eq!(
        refused(rule("x", vec![Subject::person("zé")], &["p:1"])),
        Some(Invalid::UnknownPerson("rule x".into(), "zé".into()))
    );
    assert!(matches!(refused(rule("x", vec![Subject::team("z")], &["p:1"])), Some(Invalid::UnknownTeam(..))));
    assert!(matches!(refused(rule("x", vec![Subject::org()], &["p:9"])), Some(Invalid::UnknownAccount(..))));
    assert!(matches!(refused(rule("x", vec![Subject::org()], &[])), Some(Invalid::NoAccount(..))));
    assert!(matches!(refused(rule("x", Vec::new(), &["p:1"])), Some(Invalid::NoSubject(..))));
    let mut role = rule("x", vec![Subject::org()], &["p:1"]);
    role.role = Some("giant".into());
    assert!(matches!(refused(role), Some(Invalid::UnknownRole(..))));
    for cap in [0, 101] {
        let mut capped = rule("x", vec![Subject::org()], &["p:1"]);
        capped.usage_cap = cap;
        assert!(matches!(refused(capped), Some(Invalid::Cap(..))), "{cap}");
    }
}

#[test]
fn only_one_organization_rule_per_role() {
    let two = vec![rule("a", vec![Subject::org()], &["p:1"]), rule("b", vec![Subject::org()], &["p:2"])];
    assert_eq!(validate(&two, &known(), "every role"), Err(Invalid::TwoOrgRules("every role".into())));
    let mut small = rule("b", vec![Subject::org()], &["p:2"]);
    small.role = Some("small".into());
    assert_eq!(validate(&[rule("a", vec![Subject::org()], &["p:1"]), small], &known(), "every role"), Ok(()));
    let same = vec![rule("a", vec![Subject::team("a")], &["p:1"]), rule("a", vec![Subject::team("a")], &["p:1"])];
    assert_eq!(validate(&same, &known(), "every role"), Err(Invalid::SameId("a".into())));
    assert!(Invalid::Cap("x".into()).said().iter().all(|text| text.contains("100")));
}

#[test]
fn a_rule_reads_and_writes_the_shape_the_screen_uses() {
    let text = r#"{"id":"r","name":"R","subjects":[{"kind":"team","id":"a"},{"kind":"org"}],"role":null,
        "accounts":["p:1"],"model":null,"spread":"rotate","usageCap":80,"fallsBack":true}"#;
    let read: AiRule = serde_json::from_str(text).expect("rule");
    assert_eq!((read.spread, read.usage_cap, read.falls_back), (Spread::Rotate, 80, true));
    let written = serde_json::to_value(&read).expect("json");
    assert_eq!(written["role"], serde_json::Value::Null);
    assert_eq!(written["subjects"][1], serde_json::json!({ "kind": "org" }));
    let bare: AiRule = serde_json::from_str(r#"{"id":"r"}"#).expect("defaults");
    assert_eq!((bare.usage_cap, bare.spread), (DEFAULT_CAP, Spread::Order));
    assert_eq!(split_ref(&account_ref("p", "a:b")), Some(("p", "a:b")));
}
