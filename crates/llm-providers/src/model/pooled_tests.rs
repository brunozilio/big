use std::sync::Arc;

use super::*;
use crate::model::scripted::ScriptedModel;
use crate::model::{
    BlockingTurn, BoxFuture, CancellationToken, Delta, ModelApi, ModelError, OnDelta, Reply, TurnRequest,
};
use crate::transcript::Block;

fn request() -> TurnRequest {
    TurnRequest {
        model: "m".into(),
        system: String::new(),
        messages: vec![crate::transcript::Message::user("hello")],
        tools: Vec::new(),
        effort: domain::Effort::Medium,
        max_tokens: 1000,
        intent: Default::default(),
    }
}

fn pool(apis: Vec<Arc<dyn ModelApi>>) -> Pooled {
    let labels = ["a@x.io", "b@x.io", "c@x.io"];
    Pooled::new(labels.iter().map(|label| (*label).to_owned()).zip(apis).collect())
}

fn ask(api: &dyn ModelApi) -> Result<Reply, ModelError> {
    api.turn_blocking(&request(), &mut |_| {}, &CancellationToken::new())
}

fn answer(text: &str) -> Result<Reply, ModelError> {
    ScriptedModel::reply(vec![Block::Text(text.into())])
}

fn text(reply: &Reply) -> String {
    reply.message.text()
}

#[test]
fn a_busy_account_hands_the_turn_to_the_next_which_keeps_the_run() {
    let first = Arc::new(ScriptedModel::new([Err(ModelError::Overloaded("429".into())), answer("never")]));
    let second = Arc::new(ScriptedModel::new([answer("from b"), answer("b again")]));
    let pooled = pool(vec![first.clone() as Arc<dyn ModelApi>, second.clone()]);
    let handed = ask(&pooled).expect("handed over");
    assert_eq!(text(&handed), "from b");
    assert_eq!(handed.account.as_deref(), Some("b@x.io"), "the reply names the account that answered");
    assert_eq!(text(&ask(&pooled).expect("stays")), "b again");
    assert_eq!(first.asked().len(), 1, "the busy account is not asked again this run");
}

#[test]
fn the_hand_over_is_told_with_both_accounts_names() {
    let first = Arc::new(ScriptedModel::new([Err(ModelError::Overloaded("429".into()))]));
    let second = Arc::new(ScriptedModel::new([answer("ok")]));
    let pooled = pool(vec![first as Arc<dyn ModelApi>, second]);
    let mut seen = Vec::new();
    pooled.turn_blocking(&request(), &mut |delta| seen.push(delta), &CancellationToken::new()).expect("ok");
    seen.retain(|delta| matches!(delta, Delta::HandedOver { .. }));
    assert_eq!(seen, [Delta::HandedOver { from: "a@x.io".into(), to: "b@x.io".into(), model: None }]);
}

#[test]
fn a_signed_out_account_hands_over_too() {
    let first = Arc::new(ScriptedModel::new([Err(ModelError::Unauthorized("401".into()))]));
    let second = Arc::new(ScriptedModel::new([answer("ok")]));
    let pooled = pool(vec![first as Arc<dyn ModelApi>, second]);
    assert_eq!(text(&ask(&pooled).expect("handed over")), "ok");
}

#[test]
fn other_failures_are_the_model_s_and_do_not_hand_over() {
    let first = Arc::new(ScriptedModel::new([Err(ModelError::TooLong("big".into()))]));
    let second = Arc::new(ScriptedModel::new([answer("unused")]));
    let pooled = pool(vec![first as Arc<dyn ModelApi>, second.clone()]);
    assert_eq!(ask(&pooled).map(|_| ()), Err(ModelError::TooLong("big".into())));
    assert!(second.asked().is_empty());
}

#[test]
fn when_every_account_is_busy_the_last_failure_is_told() {
    let busy = |why: &str| Arc::new(ScriptedModel::new([Err(ModelError::Overloaded(why.into()))]));
    let pooled = pool(vec![busy("a") as Arc<dyn ModelApi>, busy("b")]);
    let mut seen = Vec::new();
    let failed = pooled.turn_blocking(&request(), &mut |delta| seen.push(delta), &CancellationToken::new());
    assert_eq!(failed.map(|_| ()), Err(ModelError::Overloaded("b".into())));
    assert_eq!(seen.len(), 1, "only a real hand-over is told: {seen:?}");
}

struct HalfAnswer;

impl ModelApi for HalfAnswer {
    fn turn<'a>(
        &'a self,
        _: &'a TurnRequest,
        on: OnDelta<'a>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(async move {
            on(Delta::Text("partial".into()));
            Err(ModelError::Overloaded("cut".into()))
        })
    }
}

#[test]
fn a_turn_that_already_streamed_text_is_not_asked_again_elsewhere() {
    let second = Arc::new(ScriptedModel::new([answer("again")]));
    let pooled = pool(vec![Arc::new(HalfAnswer) as Arc<dyn ModelApi>, second.clone()]);
    assert_eq!(ask(&pooled).map(|_| ()), Err(ModelError::Overloaded("cut".into())));
    assert!(second.asked().is_empty());
}

fn serving(rule: &str, provider: &'static str, model: &str, api: Arc<dyn ModelApi>, label: &str) -> Account {
    let serves =
        Serves { provider: domain::ModelProvider::new(provider), model: model.into(), rule: Some(rule.into()) };
    Account { label: label.into(), api, serves: Some(serves) }
}

#[test]
fn a_hand_over_to_another_rule_s_account_switches_provider_and_model_and_says_so() {
    crate::testing::install();
    let first = Arc::new(ScriptedModel::new([Err(ModelError::Overloaded("429".into()))]));
    let second = Arc::new(ScriptedModel::new([answer("from the other"), answer("again")]));
    let pooled = Pooled::serving(
        "m",
        domain::ModelProvider::new("keyed"),
        vec![
            serving("first", "keyed", "m", first.clone(), "a@x.io"),
            serving("second", "keyed-too", "keyed-too:other", second.clone(), "b@x.io"),
        ],
    );
    let mut seen = Vec::new();
    let reply = pooled.turn_blocking(&request(), &mut |delta| seen.push(delta), &CancellationToken::new()).expect("ok");
    seen.retain(|delta| matches!(delta, Delta::HandedOver { .. }));
    let told = Delta::HandedOver { from: "a@x.io".into(), to: "b@x.io".into(), model: Some("keyed-too:other".into()) };
    assert_eq!(seen, [told]);
    let via = reply.via.expect("stamped");
    assert_eq!((via.provider.as_str(), via.model.as_str()), ("keyed-too", "keyed-too:other"));
    assert_eq!(via.rule.as_deref(), Some("second"));
    assert_eq!(second.asked()[0].model, "keyed-too:other", "the account is asked with its own model");
    ask(&pooled).expect("stays");
    assert_eq!(first.asked().len(), 1, "the run stays on the account it handed over to");
}

#[test]
fn a_model_the_current_account_cannot_serve_goes_to_one_that_can() {
    crate::testing::install();
    let home = Arc::new(ScriptedModel::new([answer("small from home")]));
    let away = Arc::new(ScriptedModel::new([answer("main away")]));
    let pooled = Pooled::serving(
        "m",
        domain::ModelProvider::new("keyed"),
        vec![
            serving("away", "keyed-too", "keyed-too:other", away.clone(), "b@x.io"),
            serving("home", "keyed", "m", home.clone(), "a@x.io"),
        ],
    );
    let small = TurnRequest { model: "tiny".into(), ..request() };
    let reply = pooled.turn_blocking(&small, &mut |_| {}, &CancellationToken::new()).expect("served");
    assert_eq!(text(&reply), "small from home");
    assert_eq!(reply.via.and_then(|via| via.rule).as_deref(), Some("home"));
    assert_eq!(text(&ask(&pooled).expect("main")), "main away", "the main model keeps the first account");
}
