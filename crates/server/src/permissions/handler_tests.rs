use domain::permission::{Behavior, Source, Via};

use super::store::{Fallback, Problem};

use super::*;

const NOW: u64 = 1_800_000_000_000;

#[test]
fn the_list_is_tidied_and_kept_in_the_store() {
    let store = Store::in_memory(0).expect("store");
    let body = json!({ "grants": [
        { "kind": "command", "value": "  cargo   test " },
        { "kind": "site", "value": "https://www.example.org/pt-br" },
        { "kind": "site", "value": "www.example.org" },
        { "kind": "tool", "value": "" },
        { "kind": "command", "value": "git push", "behavior": "deny" },
    ] });
    let saved = replaced(&store, &body, NOW).expect("saved");
    let bare: Vec<Rule> = saved.rules().iter().map(|rule| Rule::new(rule.grant.clone(), rule.behavior)).collect();
    assert_eq!(
        bare,
        [
            Rule::from(Grant::Command("cargo test".into())),
            Rule::from(Grant::Site("www.example.org".into())),
            Rule::new(Grant::Command("git push".into()), Behavior::Deny),
        ]
    );
    assert_eq!(kept(&store), saved);
    assert!(replaced(&store, &json!({ "grants": [{ "kind": "nope", "value": "x" }] }), NOW).is_err());
}

#[test]
fn the_defaults_come_once_and_keep_what_was_saved() {
    let store = Store::in_memory(0).expect("store");
    replaced(&store, &json!({ "grants": [{ "kind": "site", "value": "example.org" }] }), NOW).expect("saved");
    let first = seeded(&store, NOW).allowed;
    assert!(first.has(&Grant::Site("example.org".into())));
    assert!(first.has(&Grant::Command("git status".into())));
    replaced(&store, &json!({ "grants": [] }), NOW).expect("emptied");
    assert!(seeded(&store, NOW).allowed.rules().is_empty());
}

#[test]
fn a_grant_for_everything_is_refused() {
    let store = Store::in_memory(0).expect("store");
    for (kind, value) in [("site", "*"), ("command", "*"), ("site", "*.com")] {
        let body = json!({ "grants": [{ "kind": kind, "value": value }] });
        assert!(replaced(&store, &body, NOW).is_err(), "{kind} {value}");
    }
    let denied = json!({ "grants": [{ "kind": "site", "value": "*", "behavior": "deny" }] });
    assert_eq!(replaced(&store, &denied, NOW).expect("a denial for everything is fine").rules().len(), 1);
    assert!(replaced(&store, &json!({ "grants": [{ "kind": "site", "value": "*.example.org" }] }), NOW).is_ok());
}

#[test]
fn the_list_shows_its_problem_until_a_save_clears_it() {
    let store = Store::in_memory(0).expect("store");
    let dropped = vec![Rule::from(Grant::Command("*".into()))];
    set_problem(Some(Problem { fallback: Some(Fallback::LastGood), error: Some("oops".into()), dropped }));
    let shown = listed(&Allowed::default(), NOW);
    assert_eq!(
        shown["problem"],
        json!({ "fallback": "last_good", "error": "oops", "dropped": [{ "kind": "command", "value": "*", "behavior": "allow" }] })
    );
    assert!(replaced(&store, &json!({ "grants": [{ "kind": "command", "value": "*" }] }), NOW).is_err());
    assert!(problem().is_some(), "a refused save leaves the problem in view");
    replaced(&store, &json!({ "grants": [{ "kind": "command", "value": "ls" }] }), NOW).expect("saved");
    assert_eq!(problem(), None);
    assert_eq!(listed(&kept(&store), NOW)["problem"], Value::Null);
}

#[test]
fn a_new_grant_is_stamped_as_yours_and_a_kept_one_keeps_its_origin_and_ttl() {
    let store = Store::in_memory(0).expect("store");
    let ends = 4_102_444_800_000_u64;
    let approved = Rule {
        expires_at: Some(ends),
        source: Some(Source { session: Some("s-1".into()), ..Source::new(Via::Approval, 1) }),
        ..Rule::from(Grant::Tool("mcp__c__x_desk_comment".into()))
    };
    super::store::saved(&store, &Allowed::of([approved.clone()]), NOW).expect("kept");
    let named = json!({ "kind": "tool", "value": "mcp__c__x_desk_comment" });
    let forged = json!({ "kind": "command", "value": "make", "source": { "via": "approval", "at": 2 } });
    let saved = replaced(&store, &json!({ "grants": [named, forged] }), NOW).expect("saved");
    assert_eq!(saved.rules()[0], approved, "sending it back without its term does not make it last");
    assert_eq!(saved.rules()[1].source, Some(Source::new(Via::Settings, NOW)));
    assert_eq!(kept(&store), saved);
}

#[test]
fn a_rule_saved_before_there_was_a_term_keeps_its_meaning_and_its_shape() {
    let store = Store::in_memory(0).expect("store");
    let old = json!([
        { "kind": "command", "value": "make", "behavior": "allow" },
        { "kind": "site", "value": "example.org", "behavior": "deny" },
    ]);
    store.set_preference(super::store::KEY, &old).expect("old");
    let read: Allowed = serde_json::from_value(old.clone()).expect("read");
    assert!(read.live(u64::MAX, &domain::permission::Reach::default()).has(&Grant::Command("make".into())));
    super::store::saved(&store, &read, NOW).expect("saved");
    assert_eq!(listed(&kept(&store), NOW)["grants"], old);
}

#[test]
fn revoking_takes_out_one_grant_and_leaves_the_rest() {
    let store = Store::in_memory(0).expect("store");
    let body = json!({ "grants": [{ "kind": "command", "value": "make" }, { "kind": "site", "value": "example.org" }] });
    replaced(&store, &body, NOW).expect("saved");
    let left = revoked(&store, &json!({ "kind": "command", "value": "make" }), NOW).expect("revoked");
    assert_eq!(left.rules().len(), 1);
    assert!(left.has(&Grant::Site("example.org".into())));
    assert_eq!(kept(&store), left);
    assert!(revoked(&store, &json!({ "value": "make" }), NOW).is_err());
}

#[test]
fn an_expired_grant_is_neither_listed_nor_saved_again() {
    let store = Store::in_memory(0).expect("store");
    let body = json!({ "grants": [{ "kind": "command", "value": "make", "expiresAt": 1 }] });
    let saved = replaced(&store, &body, NOW).expect("saved");
    assert_eq!(listed(&saved, NOW)["grants"], json!([]));
    assert!(kept(&store).rules().is_empty());
}

#[test]
fn a_save_made_from_an_older_list_is_refused_and_brings_nothing_back() {
    let store = Store::in_memory(0).expect("store");
    let grants = json!([{ "kind": "command", "value": "make" }, { "kind": "site", "value": "example.org" }]);
    replaced(&store, &json!({ "grants": grants }), NOW).expect("saved");
    let seen = listed(&kept(&store), NOW)["version"].clone();
    let left = revoked(&store, &json!({ "kind": "command", "value": "make" }), NOW).expect("revoked");
    let late = replaced(&store, &json!({ "grants": grants, "version": seen }), NOW);
    assert_eq!(late.map_err(|error| error.status).err(), Some(StatusCode::CONFLICT));
    assert_eq!(kept(&store), left);
    let now = listed(&kept(&store), NOW)["version"].clone();
    assert!(replaced(&store, &json!({ "grants": grants, "version": now }), NOW).is_ok());
}
