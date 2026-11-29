pub mod blocks;
pub mod fold;

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::{Value, json};

use crate::Provider;
use crate::model::conversation_key::conversation_key;
use crate::model::framing::{Framed, Framing};
use crate::model::http::Response;
use crate::model::retry::{Failed, millis, retry_after};
use crate::model::{CancellationToken, ModelError, OnDelta, Reply, TurnRequest};
use fold::Folded;

const KEPT_AT_MOST: usize = 256;
const FRAMES_AT_MOST: usize = 256;
const SHOWN: usize = 300;
pub const ERROR_BODY_AT_MOST: usize = 64 * 1024;

type Remembered = HashMap<(&'static str, uuid::Uuid), (Value, usize)>;

static KEPT: Mutex<Option<Remembered>> = Mutex::new(None);

fn recalled(provider: &'static str, conversation: uuid::Uuid) -> Option<(Value, usize)> {
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.as_ref().and_then(|kept| kept.get(&(provider, conversation)).cloned())
}

fn remember(provider: &'static str, conversation: uuid::Uuid, value: Value, sent: usize) {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = kept.get_or_insert_with(HashMap::new);
    if kept.len() >= KEPT_AT_MOST && !kept.contains_key(&(provider, conversation)) {
        kept.clear();
    }
    kept.insert((provider, conversation), (value, sent));
}

#[derive(Debug, Clone)]
pub struct Asked {
    pub turn: Value,
    conversation: uuid::Uuid,
    sent: usize,
}

pub fn asked(provider: &'static dyn Provider, request: &TurnRequest) -> Asked {
    let conversation = conversation_key(request);
    let kept = recalled(provider.id(), conversation);
    let turn = blocks::turn(provider.id(), request, conversation, kept.as_ref().map(|(value, sent)| (value, *sent)));
    Asked { turn, conversation, sent: request.messages.len() + 1 }
}

#[derive(Debug)]
pub struct Opened {
    pub response: Response,
    pub framing: Framing,
    pub state: Value,
}

#[derive(Debug, Clone)]
pub struct Encoded {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub framing: Framing,
    pub state: Value,
}

pub fn encoded(provider: &dyn Provider, input: Value) -> Result<Encoded, ModelError> {
    let out = provider.encode(input)?;
    let url = out["url"].as_str().unwrap_or_default().to_owned();
    if url.is_empty() {
        return Err(ModelError::Provider(format!("{} encoded a turn without a URL", provider.name())));
    }
    let headers: Vec<(String, String)> = serde_json::from_value(out["headers"].clone()).unwrap_or_default();
    let body = match &out["body"] {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let framing = match out["framing"].as_str() {
        Some(named) => Framing::named(named),
        None => Framing::named(provider.framing()),
    }
    .map_err(ModelError::Provider)?;
    Ok(Encoded { url, headers, body, framing, state: out["state"].clone() })
}

fn plain(status: u16, body: &str) -> String {
    let shown: String = body.trim().chars().take(SHOWN).collect();
    if shown.is_empty() {
        format!("provider returned HTTP {status}")
    } else {
        format!("provider returned HTTP {status}: {shown}")
    }
}

pub(crate) fn classified(provider: &dyn Provider, status: u16, headers: &[(String, String)], body: &str) -> Failed {
    let declared = provider.classify(status, headers, body).unwrap_or_default();
    let message = match declared.message.trim() {
        "" => plain(status, body),
        told => told.to_owned(),
    };
    let kind = match (declared.kind.as_str(), status) {
        ("", 401 | 403) => "unauthorized",
        ("", 413) => "too_long",
        ("", 429 | 500..=599) => "overloaded",
        (kind, _) => kind,
    };
    Failed {
        error: fold::failure(kind, message),
        retry_after: millis(declared.retry_after_ms).or_else(|| retry_after(headers, SystemTime::now())),
    }
}

pub(crate) async fn refused(provider: &dyn Provider, response: Response, cancel: &CancellationToken) -> Failed {
    let (status, headers) = (response.status, response.headers);
    match response.body.capped(cancel, ERROR_BODY_AT_MOST).await {
        Ok(bytes) => classified(provider, status, &headers, &String::from_utf8_lossy(&bytes)),
        Err(error) => error.into(),
    }
}

fn framed(
    provider: &dyn Provider,
    state: &Value,
    frames: Vec<Value>,
    end: bool,
) -> Result<(Value, Vec<Value>), ModelError> {
    let out = provider.frame(json!({ "state": state, "frames": frames, "end": end }))?;
    let events = out["out"].as_array().cloned().unwrap_or_default();
    Ok((out["state"].clone(), events))
}

pub(crate) async fn answer(
    provider: &'static dyn Provider,
    asked: &Asked,
    opened: Opened,
    on: OnDelta<'_>,
    cancel: &CancellationToken,
) -> Result<Reply, Failed> {
    if !(200..300).contains(&opened.response.status) {
        return Err(refused(provider, opened.response, cancel).await);
    }
    let mut framed_body = Framed::new(opened.response.body, opened.framing);
    let mut state = opened.state;
    let mut folded = Folded::default();
    loop {
        let frames = framed_body.batch(FRAMES_AT_MOST, cancel).await?;
        let end = frames.is_empty();
        let (next, events) = framed(provider, &state, frames, end)?;
        state = next;
        folded
            .take(&events, on)
            .map_err(|refused| Failed { error: refused.error, retry_after: refused.retry_after })?;
        if folded.done {
            if let Some(keep) = folded.keep.take() {
                remember(provider.id(), asked.conversation, keep, asked.sent);
            }
            return Ok(folded.reply());
        }
        if end {
            return Err(ModelError::Network("the stream ended before the turn finished".into()).into());
        }
    }
}
