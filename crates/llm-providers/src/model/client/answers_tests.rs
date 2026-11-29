use std::sync::Arc;

use domain::ModelProvider;
use domain::provider::ProviderKey;
use serde_json::{Value, json};

use super::ProviderClient;
use crate::model::http::ScriptedHttp;
use crate::model::{BlockingTurn, CancellationToken, Delta, ModelError, Reply, TurnRequest};
use crate::transcript::{Block, Message, ReasoningOrigin, StopReason};

fn installed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    crate::providers::install_scripted(&root, "providers/turned/index.ts").unwrap_or_else(|error| panic!("{error}"));
}

fn request(model: &str) -> TurnRequest {
    TurnRequest {
        model: format!("turned:{model}"),
        system: "Be brief.".into(),
        messages: vec![Message::user("hi"), Message::assistant(vec![Block::Text("hello".into())]), Message::user("again")],
        tools: Vec::new(),
        effort: domain::Effort::XHigh,
        max_tokens: 100,
        intent: Default::default(),
    }
}

fn client(http: &Arc<ScriptedHttp>) -> ProviderClient {
    installed();
    ProviderClient::new(ModelProvider::new("turned"), Arc::clone(http) as _, Arc::new(ProviderKey::new("key-1".to_owned())))
}

fn answers(answers: Vec<(u16, &str)>) -> Arc<ScriptedHttp> {
    Arc::new(ScriptedHttp::new(answers.into_iter().map(|(status, text)| (status, text.to_owned()))))
}

fn run(asked: &TurnRequest, answers: Vec<(u16, &str)>) -> (Result<Reply, ModelError>, Vec<Delta>, Arc<ScriptedHttp>) {
    let http = self::answers(answers);
    let mut deltas = Vec::new();
    let reply = client(&http).turn_blocking(asked, &mut |delta| deltas.push(delta), &CancellationToken::new());
    (reply, deltas, http)
}

fn sent(http: &ScriptedHttp) -> Vec<Value> {
    http.sent().iter().map(|sent| serde_json::from_str(&sent.body).unwrap_or_default()).collect()
}

#[test]
fn the_provider_encodes_the_turn_and_its_frames_fold_into_the_reply() {
    let stream = "{\"k\":\"pl\"}\n{\"k\":\"an\"}\n{\"sig\":\"s1\"}\n{\"noise\":1}\n{\"t\":\"o\"}\n{\"t\":\"k\"}\n{\"call\":\"Read\"}\n{\"end\":\"tool_use\"}\n{\"t\":\"late\"}\n";
    let (reply, deltas, http) = run(&request("fast"), vec![(200, stream)]);
    let reply = reply.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        reply.message.blocks,
        [
            Block::Thinking { text: "plan".into(), payload: Some(json!("s1")), origin: Some(ReasoningOrigin::of("turned")) },
            Block::Text("ok".into()),
            Block::ToolUse { id: "c1".into(), name: "Read".into(), input: json!({"path": "a"}) },
        ]
    );
    assert_eq!(reply.stop, StopReason::ToolUse);
    assert_eq!((reply.usage.input, reply.usage.output, reply.usage.cache_read), (4, 2, 9), "every frame was there in one batch");
    assert_eq!(reply.served.as_deref(), Some("model-x"));
    assert_eq!(deltas.len(), 4);
    let out = &http.sent()[0];
    assert_eq!(out.url, "https://turned.test/turn/fast");
    assert_eq!(out.headers, [("authorization".to_owned(), "Bearer key-1".to_owned())]);
    let turn = &sent(&http)[0]["turn"];
    assert_eq!((turn["model"].as_str(), turn["effort"].as_str(), turn["system"].as_str()), (Some("fast"), Some("xhigh"), Some("Be brief.")));
    assert_eq!(turn["messages"][1], json!({"role": "assistant", "blocks": [{"type": "text", "text": "hello"}]}));
    assert_eq!(turn["intent"]["key"], turn["conversation"]);
}

#[test]
fn a_turn_may_pick_its_own_framing() {
    let (reply, _, _) = run(&request("lines"), vec![(200, "data: {\"t\":\"hi\"}\n\ndata: {\"end\":\"end_turn\"}\n\n")]);
    assert_eq!(reply.map(|reply| (reply.message.text(), reply.stop)), Ok(("hi".into(), StopReason::EndTurn)));
}

#[test]
fn a_stream_that_ends_before_done_after_text_fails_without_a_retry() {
    let (reply, _, http) = run(&request("fast"), vec![(200, "{\"t\":\"o\"}\n"); 4]);
    assert!(matches!(reply, Err(ModelError::Network(_))), "{reply:?}");
    assert_eq!(http.sent().len(), 1);
}

#[test]
fn an_error_read_in_a_frame_before_anything_was_shown_is_retried() {
    let (reply, _, http) = run(&request("fast"), vec![(200, "{\"fail\":\"busy\"}\n"), (200, "{\"t\":\"ok\"}\n{\"end\":\"end_turn\"}\n")]);
    assert_eq!(reply.map(|reply| reply.message.text()), Ok("ok".into()));
    assert_eq!(http.sent().len(), 2);
    let (failed, _, _) = run(&request("fast"), vec![(200, "{\"fail\":\"busy\"}\n"); 4]);
    assert_eq!(failed.map(|reply| reply.stop), Err(ModelError::Overloaded("busy".into())));
}

#[test]
fn a_refusal_is_classified_by_the_provider_or_else_by_its_status() {
    let (reply, _, http) = run(&request("fast"), vec![(400, "far too long")]);
    assert_eq!(reply.map(|reply| reply.stop), Err(ModelError::TooLong("the turn is too long".into())));
    assert_eq!(http.sent().len(), 1);
    let (reply, _, http) = run(&request("fast"), vec![(429, "{}"), (200, "{\"end\":\"end_turn\"}\n")]);
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(http.sent().len(), 2, "the wait the provider asked for is short, so it is asked again");
    let (reply, _, _) = run(&request("fast"), vec![(403, "expired")]);
    assert_eq!(reply.map(|reply| reply.stop), Err(ModelError::Unauthorized("provider returned HTTP 403: expired".into())));
    let (reply, _, _) = run(&request("fast"), vec![(418, "")]);
    assert_eq!(reply.map(|reply| reply.stop), Err(ModelError::Provider("provider returned HTTP 418".into())));
}

#[test]
fn what_the_provider_keeps_comes_back_on_the_next_turn_of_the_same_conversation() {
    let http = answers(vec![(200, "{\"keep\":{\"thread\":\"t1\"}}\n"), (200, "{\"end\":\"end_turn\"}\n")]);
    let api = client(&http);
    let mut asked = request("kept");
    asked.messages[0] = Message::user("a conversation of its own");
    assert!(api.turn_blocking(&asked, &mut |_| {}, &CancellationToken::new()).is_ok());
    asked.messages.push(Message::assistant(vec![Block::Text("fine".into())]));
    asked.messages.push(Message::user("bye"));
    assert!(api.turn_blocking(&asked, &mut |_| {}, &CancellationToken::new()).is_ok());
    let sent = sent(&http);
    assert_eq!(sent[0]["turn"]["kept"], Value::Null);
    assert_eq!(sent[1]["turn"]["kept"], json!({ "value": { "thread": "t1" }, "sent": 4 }));
    assert_eq!(sent[0]["turn"]["conversation"], sent[1]["turn"]["conversation"]);
}
