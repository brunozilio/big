use serde_json::json;

use super::super::{
    Allowed, Behavior, Bounds, Call, Effect, Grant, Lasting, PolicyContext, PolicyEngine, Reach, Remembered, Rule,
    Standing, Verdict, Within,
};
use super::*;
use crate::PermissionMode;
use crate::operation::{Kind, Operation, Permission, Risk};

const DAY: u64 = 24 * 60 * 60;

fn tool(name: &str) -> Call<'_> {
    Call { tool: name, subject: "", effects: &[] }
}

fn expiring(at: u64) -> Rule {
    Rule { expires_at: Some(at), ..Rule::from(Grant::Tool("mcp__c__x_tracker_comment".into())) }
}

fn comment() -> Operation {
    Operation {
        server: "connectors".into(),
        effects: vec![Kind::Write],
        risk: Risk::Low,
        recipients: Vec::new(),
        free_text: true,
        permission: Permission::default(),
    }
}

#[test]
fn a_grant_stops_applying_when_its_ttl_runs_out() {
    let start = 1_700_000_000_000;
    let ttl = 30 * DAY * 1000;
    let list = Allowed::of([expiring(start + ttl)]);
    let effects = [Effect::Operation(comment())];
    let call = Call { tool: "mcp__c__x_tracker_comment", subject: "", effects: &effects };
    let anywhere = Reach::default();
    assert!(list.live(start, &anywhere).covers(&call));
    assert!(list.live(start + ttl - 1, &anywhere).covers(&call));
    assert!(!list.live(start + ttl, &anywhere).covers(&call), "the grant ends at its ttl");
    assert!(list.current(start + ttl).rules().is_empty());
    assert!(list.kept(start + ttl).rules().is_empty(), "an expired grant is not saved again");
}

#[test]
fn a_saved_grant_without_a_ttl_keeps_applying_and_reads_back_the_same() {
    let saved = json!([{ "kind": "tool", "value": "mcp__c__x_tracker_comment", "behavior": "allow" }]);
    let list: Allowed = serde_json::from_value(saved.clone()).expect("the old format");
    let effects = [Effect::Operation(comment())];
    let call = Call { tool: "mcp__c__x_tracker_comment", subject: "", effects: &effects };
    assert!(list.live(u64::MAX, &Reach::default()).covers(&call));
    assert_eq!(serde_json::to_value(&list).ok(), Some(saved));
}

#[test]
fn an_expiry_never_lifts_a_denial_or_an_ask() {
    let denied = Rule { behavior: Behavior::Deny, ..expiring(10) };
    let asked = Rule { behavior: Behavior::Ask, grant: Grant::Tool("mcp__c__x_code_merge".into()), ..expiring(10) };
    let list = Allowed::of([denied, asked]).live(20, &Reach::default());
    assert_eq!(list.verdict(&tool("mcp__c__x_tracker_comment")), Some(Behavior::Deny));
    assert_eq!(list.verdict(&tool("mcp__c__x_code_merge")), Some(Behavior::Ask));
}

#[test]
fn a_grant_for_one_session_applies_only_there_and_is_not_saved() {
    let mine = Rule { scope: Some(Within::Session("s-1".into())), ..Rule::from(Grant::Command("make".into())) };
    let mut list = Allowed::of([mine.clone()]);
    assert!(list.live(0, &Reach::session("s-1")).has(&Grant::Command("make".into())));
    assert!(!list.live(0, &Reach::session("s-2")).has(&Grant::Command("make".into())));
    assert!(list.kept(0).rules().is_empty());
    let always = Rule::from(Grant::Command("make".into()));
    assert!(list.consented(always.clone()), "the wider grant sits beside the narrow one");
    assert_eq!(list.rules().len(), 2);
    assert!(list.revoke(&mine));
    assert_eq!(list.rules(), [always]);
}

#[test]
fn approving_again_replaces_an_expired_grant() {
    let mut list = Allowed::of([expiring(10)]);
    let renewed = expiring(99);
    assert!(list.consented(renewed.clone()));
    assert_eq!(list.rules(), [renewed]);
}

fn asked(standing: Standing) -> Asked {
    Asked { standing, rememberable: true, free_text: false, listed: true }
}

#[test]
fn what_is_offered_follows_the_standing_and_the_text() {
    let ttl = Lasting::For(30 * DAY);
    let acts = offered(asked(Standing::Acts), ttl);
    assert_eq!(acts, Offer { scopes: vec![Scope::Session, Scope::Always], ttl: Some(30 * DAY) });
    assert_eq!(acts.widest(), Some(Scope::Always));
    let typed = offered(Asked { free_text: true, ..asked(Standing::Acts) }, ttl);
    assert_eq!(typed.scopes, [Scope::Session], "free text is never allowed for good");
    assert_eq!(offered(asked(Standing::ReadsOutside), ttl).scopes, [Scope::Turn]);
    assert!(offered(asked(Standing::EditsGuarded), ttl).is_empty());
    assert_eq!(offered(Asked { listed: false, ..asked(Standing::Acts) }, ttl).scopes, [Scope::Turn]);
    assert_eq!(offered(asked(Standing::Acts), Lasting::Refused).scopes, [Scope::Session]);
    assert_eq!(offered(asked(Standing::Acts), Lasting::Forever).ttl, None);
    assert!(offered(Asked { rememberable: false, ..asked(Standing::Acts) }, ttl).is_empty());
    assert_eq!(acts.takes(Consent::to(Scope::Turn)), None, "a scope that was not offered is not taken");
    assert_eq!(Consent { scope: Scope::Always, ttl: Some(DAY) }.lasting(&acts), Some(DAY));
    assert_eq!(Consent { scope: Scope::Always, ttl: Some(90 * DAY) }.lasting(&acts), Some(30 * DAY));
}

#[test]
fn always_is_not_offered_for_sending_a_free_text_outside() {
    let send = Operation {
        server: "connectors".into(),
        effects: vec![Kind::SendExternal, Kind::Pii],
        risk: Risk::Medium,
        recipients: vec!["ana@example.com".into()],
        free_text: true,
        permission: Permission::default(),
    };
    let effects = [Effect::Operation(send)];
    let call = Call { tool: "mcp__c__x_email_send", subject: "email.send", effects: &effects };
    let list = Allowed::of([Grant::Tool("mcp__c__x_email_send".into())]);
    let (remembered, bounds) = (Remembered::default(), Bounds::default());
    let cx = PolicyContext {
        mode: PermissionMode::Auto,
        ceiling: None,
        remembered: &remembered,
        bounds: &bounds,
        no_prompts: false,
        allowed: Some(&list),
    };
    let judgement = PolicyEngine::judge(&call, &cx);
    let Verdict::Ask { rememberable, .. } = judgement.verdict else { panic!("a send is asked") };
    let free_text = effects.iter().any(|effect| matches!(effect, Effect::Operation(op) if op.free_text));
    let offer =
        offered(Asked { standing: judgement.standing, rememberable, free_text, listed: true }, Lasting::Forever);
    assert!(!offer.scopes.contains(&Scope::Always), "{offer:?}");
}

fn judged(call: &Call<'_>, list: &Allowed) -> (Standing, Verdict) {
    let (remembered, bounds) = (Remembered::default(), Bounds::default());
    let cx = PolicyContext {
        mode: PermissionMode::Auto,
        ceiling: None,
        remembered: &remembered,
        bounds: &bounds,
        no_prompts: false,
        allowed: Some(list),
    };
    let judgement = PolicyEngine::judge(call, &cx);
    (judgement.standing, judgement.verdict)
}

fn offer_for(standing: Standing, verdict: &Verdict) -> Offer {
    let Verdict::Ask { rememberable, .. } = verdict else { panic!("asked: {verdict:?}") };
    offered(Asked { standing, rememberable: *rememberable, free_text: false, listed: true }, Lasting::Forever)
}

#[test]
fn the_floor_a_strict_action_an_ask_rule_and_a_hook_never_offer_to_remember() {
    let strict = Operation { effects: vec![Kind::Destructive], risk: Risk::High, free_text: false, ..comment() };
    let strict = [Effect::Operation(strict)];
    let plain = [Effect::Operation(Operation { free_text: false, ..comment() })];
    let tool = "mcp__c__x_tracker_close";
    let granted = Allowed::of([Grant::Tool(tool.into())]);
    let asked = Allowed::of([Rule::new(Grant::Tool(tool.into()), Behavior::Ask)]);
    let hidden = Call { tool, subject: "close ok\u{202E}exe", effects: &plain };
    let cases = [
        ("floor", judged(&hidden, &Allowed::default())),
        ("strict", judged(&Call { tool, subject: "close", effects: &strict }, &granted)),
        ("ask rule", judged(&Call { tool, subject: "close", effects: &plain }, &asked)),
    ];
    for (named, (standing, verdict)) in cases {
        assert!(offer_for(standing, &verdict).is_empty(), "{named}: {verdict:?}");
    }
    let (standing, open) = judged(&Call { tool, subject: "close", effects: &plain }, &Allowed::default());
    assert!(!offer_for(standing, &open).is_empty(), "an ordinary action still offers");
    let judgement = super::super::Judgement { verdict: open, standing, subject: "close".into(), guarded: None };
    assert!(offer_for(standing, &judgement.asking(super::super::Reason::Hook)).is_empty(), "hook");
}

#[test]
fn a_scope_reads_back_by_its_word() {
    assert_eq!(Scope::named(" session "), Some(Scope::Session));
}
