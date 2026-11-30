use std::sync::Arc;

use agent_engine::model::scripted::ScriptedModel;
use agent_engine::transcript::{Block, Message};
use domain::permission::{Allowed, Behavior, Consent, Grant, Manual, Rule, Scope, Via, Within, allowed};
use domain::{AskKind, Decision, EngineEvent};
use serde_json::json;

use crate::{Rig, tool_use};

const START: u64 = 1_800_000_000_000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn installed(rules: Vec<Rule>) -> Arc<Manual> {
    let clock = Arc::new(Manual::at(START));
    allowed::install(Allowed::of(rules), Arc::new(|_: &Allowed| {}), clock.clone());
    clock
}

fn touched(decision: Decision) -> (Rig, Vec<AskKind>) {
    let rig = Rig::new(domain::Reviewer::Human);
    let model = ScriptedModel::new([
        ScriptedModel::reply(vec![tool_use("t1", "Bash", json!({"command": "touch one"}))]),
        ScriptedModel::reply(vec![tool_use("t2", "Bash", json!({"command": "touch one"}))]),
        ScriptedModel::reply(vec![Block::Text("Ok.".into())]),
    ]);
    let answerer = crate::answering(&rig, decision);
    rig.run(&model, &mut vec![Message::user("touch")]).expect("run");
    answerer.join().expect("answerer");
    let asked = rig
        .events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Asked(ask) => Some(ask.kind),
            _ => None,
        })
        .collect();
    (rig, asked)
}

fn touch() -> Grant {
    Grant::Command("touch one".into())
}

#[test]
fn a_grant_for_the_chat_is_kept_for_this_session_only_and_says_where_it_came_from() {
    installed(Vec::new());
    let (rig, asked) = touched(Decision::AllowFor(Consent::to(Scope::Session)));
    assert_eq!(asked.len(), 1, "the second call runs on the grant: {asked:?}");
    let Some(AskKind::Permission { consent, .. }) = asked.first() else { panic!("a permission ask") };
    assert_eq!(consent.scopes, [Scope::Session, Scope::Always]);
    assert_eq!(consent.ttl, Some(30 * 24 * 60 * 60));
    let all = allowed::everything().expect("installed");
    let rule = all.rules().iter().find(|rule| rule.grant == touch()).expect("granted");
    assert_eq!(rule.scope, Some(Within::Session(rig.workspace.session_id.clone())));
    assert_eq!(rule.expires_at, None);
    let source = rule.source.clone().expect("an origin");
    assert_eq!((source.via, source.at), (Via::Approval, START));
    assert_eq!(source.session, Some(rig.workspace.session_id.clone()));
    assert!(allowed::global().is_some_and(|list| list.rules().is_empty()), "other sessions do not see it");
}

#[test]
fn always_lasts_as_long_as_the_policy_says_on_the_installed_clock() {
    installed(Vec::new());
    let (_, asked) = touched(Decision::AllowAlways);
    assert_eq!(asked.len(), 1);
    let all = allowed::everything().expect("installed");
    let rule = all.rules().first().expect("granted");
    assert_eq!((rule.scope.clone(), rule.expires_at), (None, Some(START + 30 * DAY_MS)));
}

#[test]
fn the_chat_asks_again_once_the_grant_runs_out() {
    let clock = installed(vec![Rule { expires_at: Some(START + DAY_MS), ..Rule::new(touch(), Behavior::Allow) }]);
    assert!(touched(Decision::Deny).1.is_empty(), "the grant still holds");
    clock.set(START + DAY_MS);
    assert_eq!(touched(Decision::Deny).1.len(), 2, "expired, so each call asks");
}

#[test]
fn the_chat_asks_again_once_the_grant_is_revoked() {
    installed(vec![Rule::new(touch(), Behavior::Allow)]);
    assert!(touched(Decision::Deny).1.is_empty());
    allowed::change(|list| {
        list.revoke(&Rule::new(touch(), Behavior::Allow));
    });
    assert_eq!(touched(Decision::Deny).1.len(), 2);
}

#[test]
fn a_shorter_term_is_kept_for_every_scope_and_a_longer_one_is_cut_to_what_was_offered() {
    let granted = |scope, ttl| {
        installed(Vec::new());
        touched(Decision::AllowFor(Consent { scope, ttl: Some(ttl) }));
        let all = allowed::everything().expect("installed");
        all.rules().first().map(|rule| rule.expires_at)
    };
    assert_eq!(granted(Scope::Always, 60), Some(Some(START + 60_000)));
    assert_eq!(granted(Scope::Always, 90 * 24 * 60 * 60), Some(Some(START + 30 * DAY_MS)));
    assert_eq!(granted(Scope::Session, 60), Some(Some(START + 60_000)));
}

#[test]
fn a_scope_that_was_not_offered_allows_only_this_once() {
    for scope in [Scope::Turn, Scope::Item, Scope::Workflow, Scope::Once] {
        installed(Vec::new());
        let (_, asked) = touched(Decision::AllowFor(Consent::to(scope)));
        assert_eq!(asked.len(), 2, "{scope:?}");
        assert!(allowed::everything().is_some_and(|list| list.rules().is_empty()));
    }
}
