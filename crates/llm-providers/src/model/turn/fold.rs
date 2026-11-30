use serde_json::Value;

use crate::model::retry::Failed;
use crate::model::{Delta, ModelError, Reply};
use crate::transcript::{Block, Message, ReasoningOrigin, StopReason, Usage};

#[derive(Debug, Default)]
pub(crate) struct Folded {
    blocks: Vec<Block>,
    open: bool,
    usage: Usage,
    served: Option<String>,
    stop: Option<StopReason>,
    pub keep: Option<Value>,
    pub done: bool,
}

pub fn failure(kind: &str, message: String) -> ModelError {
    match kind {
        "unauthorized" => ModelError::Unauthorized(message),
        "overloaded" => ModelError::Overloaded(message),
        "too_long" => ModelError::TooLong(message),
        "network" => ModelError::Network(message),
        _ => ModelError::Provider(message),
    }
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn stop_named(reason: &str) -> StopReason {
    match reason {
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "refusal" => StopReason::Refusal,
        "pause_turn" => StopReason::PauseTurn,
        _ => StopReason::EndTurn,
    }
}

fn refused(event: &Value) -> Failed {
    let message = Some(text(event, "message")).filter(|message| !message.is_empty());
    let message = message.unwrap_or_else(|| "the provider failed the turn".to_owned());
    Failed {
        error: failure(event["kind"].as_str().unwrap_or_default(), message),
        retry_after: crate::model::retry::millis(event["retry_after_ms"].as_f64()),
    }
}

impl Folded {
    pub(crate) fn take(&mut self, events: &[Value], on: &mut dyn FnMut(Delta)) -> Result<(), Failed> {
        for event in events {
            if event["type"] == "error" {
                return Err(refused(event));
            }
            self.event(event, on);
            if self.done {
                break;
            }
        }
        Ok(())
    }

    fn event(&mut self, event: &Value, on: &mut dyn FnMut(Delta)) {
        match event["type"].as_str().unwrap_or_default() {
            "text" => self.text(text(event, "text"), on),
            "thinking" => self.thinking(text(event, "text"), on),
            "seal" => self.seal(event),
            "break" => self.open = false,
            "block" => self.block(&event["block"]),
            "tool_input" => on(Delta::ToolInput { name: text(event, "name"), piece: text(event, "piece") }),
            "searching" => on(Delta::Searching { id: text(event, "id"), query: text(event, "query") }),
            "searched" => on(Delta::Searched { id: text(event, "id"), found: text(event, "found") }),
            "usage" => self.usage(event),
            "stop" => self.stop = Some(stop_named(event["reason"].as_str().unwrap_or_default())),
            "served" => self.served = Some(text(event, "model")).filter(|served| !served.is_empty()),
            "keep" => self.keep = Some(event["value"].clone()),
            "done" => self.done = true,
            _ => {}
        }
    }

    fn text(&mut self, piece: String, on: &mut dyn FnMut(Delta)) {
        if piece.is_empty() {
            return;
        }
        match self.blocks.last_mut() {
            Some(Block::Text(open)) if self.open => open.push_str(&piece),
            _ => self.blocks.push(Block::Text(piece.clone())),
        }
        self.open = true;
        on(Delta::Text(piece));
    }

    fn thinking(&mut self, piece: String, on: &mut dyn FnMut(Delta)) {
        if piece.is_empty() {
            return;
        }
        match self.blocks.last_mut() {
            Some(Block::Thinking { text, payload: None, .. }) if self.open => text.push_str(&piece),
            _ => self.blocks.push(Block::Thinking { text: piece.clone(), payload: None, origin: None }),
        }
        self.open = true;
        on(Delta::Thinking(piece));
    }

    fn seal(&mut self, event: &Value) {
        let sealed = Some(event["payload"].clone()).filter(|payload| !payload.is_null());
        let named = event["origin"].as_str().filter(|origin| !origin.is_empty()).map(ReasoningOrigin::named);
        if !matches!(self.blocks.last(), Some(Block::Thinking { .. })) {
            self.blocks.push(Block::Thinking { text: String::new(), payload: None, origin: None });
        }
        if let Some(Block::Thinking { payload, origin, .. }) = self.blocks.last_mut() {
            *payload = sealed;
            *origin = named;
        }
        self.open = false;
    }

    fn block(&mut self, value: &Value) {
        self.open = false;
        if let Some(block) = super::blocks::received(value) {
            self.blocks.push(block);
        }
    }

    fn usage(&mut self, event: &Value) {
        let set = |into: &mut u64, key: &str| {
            if let Some(count) = event[key].as_u64() {
                *into = count;
            }
        };
        set(&mut self.usage.input, "input");
        set(&mut self.usage.output, "output");
        set(&mut self.usage.cache_read, "cache_read");
        set(&mut self.usage.cache_write, "cache_write");
        set(&mut self.usage.searches, "searches");
        if let Some(by_lifetime) = event["cache_writes"].as_object() {
            let read = |(name, tokens): (&String, &Value)| Some((name.trim().to_owned(), tokens.as_u64()?));
            self.usage.cache_writes = by_lifetime.iter().filter_map(read).collect();
        }
        if let Some(by_name) = event["modalities"].as_object() {
            let count = |tokens: &Value, key: &str| tokens[key].as_u64().unwrap_or_default();
            let read = |tokens: &Value| domain::billing::ModalityTokens {
                input: count(tokens, "input"),
                output: count(tokens, "output"),
                cache_read: count(tokens, "cache_read"),
            };
            self.usage.modalities =
                by_name.iter().map(|(name, tokens)| (name.trim().to_ascii_lowercase(), read(tokens))).collect();
        }
    }

    pub fn reply(self) -> Reply {
        Reply {
            message: Message::assistant(self.blocks),
            stop: self.stop.unwrap_or(StopReason::EndTurn),
            usage: self.usage,
            served: self.served,
            account: None,
            batched: false,
            basis: None,
            via: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn folded(events: Value) -> (Result<Reply, ModelError>, Vec<Delta>) {
        let mut seen = Vec::new();
        let mut folded = Folded::default();
        let events = events.as_array().cloned().unwrap_or_default();
        let taken = folded.take(&events, &mut |delta| seen.push(delta));
        (taken.map(|()| folded.reply()).map_err(|failed| failed.error), seen)
    }

    #[test]
    fn the_last_split_by_modality_is_the_one_kept_and_the_searches_stand_apart_from_it() {
        let (reply, _) = folded(json!([
            {"type": "usage", "input": 90, "modalities": {"AUDIO": {"input": 40}}},
            {"type": "usage", "searches": 2, "cache_write": 7, "cache_writes": {"short": 3, "long": 4, "odd": "x"}},
            {"type": "usage", "input": 100, "modalities": {"audio": {"input": 60, "cache_read": 5}, "image": {"output": 3}}},
            {"type": "stop", "reason": "end_turn"}, {"type": "done"},
        ]));
        let usage = reply.unwrap_or_else(|error| panic!("{error}")).usage;
        assert_eq!((usage.input, usage.searches, usage.modalities.len()), (100, 2, 2));
        assert_eq!(usage.cache_writes, [("short".to_owned(), 3), ("long".to_owned(), 4)].into());
        let audio = usage.modalities.get("audio").copied().unwrap_or_default();
        assert_eq!((audio.input, audio.output, audio.cache_read), (60, 0, 5));
        assert_eq!(usage.modalities.get("image").map(|tokens| tokens.output), Some(3));
    }

    #[test]
    fn pieces_of_text_and_reasoning_join_their_open_block_until_a_break() {
        let (reply, seen) = folded(json!([
            {"type": "thinking", "text": "pl"}, {"type": "thinking", "text": "an"},
            {"type": "seal", "payload": {"sig": 1}, "origin": "o"},
            {"type": "text", "text": "a"}, {"type": "text", "text": "b"}, {"type": "break"},
            {"type": "text", "text": "c"},
            {"type": "block", "block": {"type": "tool_use", "id": "t", "name": "Read", "input": {"p": 1}}},
            {"type": "text", "text": "d"},
            {"type": "usage", "input": 3, "output": 4}, {"type": "usage", "output": 5},
            {"type": "stop", "reason": "tool_use"}, {"type": "served", "model": "m-2"}, {"type": "done"},
            {"type": "text", "text": "after the end"},
        ]));
        let reply = reply.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            reply.message.blocks,
            [
                Block::Thinking {
                    text: "plan".into(),
                    payload: Some(json!({"sig": 1})),
                    origin: Some(ReasoningOrigin::of("o"))
                },
                Block::Text("ab".into()),
                Block::Text("c".into()),
                Block::ToolUse { id: "t".into(), name: "Read".into(), input: json!({"p": 1}) },
                Block::Text("d".into()),
            ]
        );
        assert_eq!((reply.usage.input, reply.usage.output), (3, 5));
        assert_eq!((reply.stop, reply.served.as_deref()), (StopReason::ToolUse, Some("m-2")));
        assert_eq!(seen.len(), 6);
    }

    #[test]
    fn a_seal_without_reasoning_before_it_keeps_the_payload_alone() {
        let (reply, _) =
            folded(json!([{"type": "text", "text": "a"}, {"type": "seal", "payload": "p", "origin": "o"}]));
        let blocks = reply.map(|reply| reply.message.blocks).unwrap_or_default();
        assert_eq!(
            blocks[1],
            Block::Thinking { text: String::new(), payload: Some(json!("p")), origin: Some(ReasoningOrigin::of("o")) }
        );
    }

    #[test]
    fn an_error_names_its_kind_and_live_pieces_are_only_shown() {
        let (reply, seen) = folded(json!([
            {"type": "tool_input", "name": "Read", "piece": "{"},
            {"type": "searching", "id": "s", "query": "q"}, {"type": "searched", "id": "s", "found": "f"},
            {"type": "error", "kind": "too_long", "message": "big"},
        ]));
        assert_eq!(reply.err(), Some(ModelError::TooLong("big".into())));
        assert_eq!(seen.len(), 3);
        for (kind, error) in [
            ("unauthorized", ModelError::Unauthorized("m".into())),
            ("overloaded", ModelError::Overloaded("m".into())),
            ("network", ModelError::Network("m".into())),
            ("other", ModelError::Provider("m".into())),
        ] {
            assert_eq!(failure(kind, "m".into()), error);
        }
    }
}
