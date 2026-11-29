use serde_json::{Value, json};

use crate::model::TurnRequest;
use crate::transcript::{Block, Message, ReasoningOrigin, Role};

fn image(image: &domain::Image) -> Value {
    json!({ "media_type": image.media_type, "data": image.data })
}

fn image_of(value: &Value) -> Option<domain::Image> {
    serde_json::from_value(value.clone()).ok()
}

pub fn sent(block: &Block) -> Value {
    match block {
        Block::Text(text) => json!({ "type": "text", "text": text }),
        Block::Reminder(_) => json!({ "type": "reminder", "text": block.sent_text().unwrap_or_default() }),
        Block::Image(shown) => {
            let mut value = image(shown);
            value["type"] = json!("image");
            value
        }
        Block::ToolUse { id, name, input } => json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
        Block::ToolResult { id, content, is_error } => {
            json!({ "type": "tool_result", "id": id, "content": content, "is_error": is_error })
        }
        Block::ToolResultRich { id, content, images, is_error } => json!({
            "type": "tool_result", "id": id, "content": content, "is_error": is_error,
            "images": images.iter().map(image).collect::<Vec<_>>(),
        }),
        Block::Thinking { text, payload, origin } => json!({
            "type": "thinking", "text": text, "payload": payload, "origin": origin.as_ref().map(|origin| &origin.0),
        }),
        Block::Native { origin, item } => json!({ "type": "native", "origin": origin.0, "item": item }),
    }
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn origin(value: &Value) -> Option<ReasoningOrigin> {
    value["origin"].as_str().filter(|origin| !origin.is_empty()).map(ReasoningOrigin::named)
}

fn result(value: &Value) -> Block {
    let (id, content, is_error) = (text(value, "id"), text(value, "content"), value["is_error"] == true);
    match value["images"].as_array() {
        Some(images) => {
            Block::ToolResultRich { id, content, is_error, images: images.iter().filter_map(image_of).collect() }
        }
        None => Block::ToolResult { id, content, is_error },
    }
}

pub fn received(value: &Value) -> Option<Block> {
    Some(match value["type"].as_str()? {
        "text" => Block::Text(text(value, "text")),
        "reminder" => Block::Reminder(text(value, "text")),
        "image" => Block::Image(image_of(value)?),
        "tool_use" => Block::ToolUse {
            id: text(value, "id"),
            name: text(value, "name"),
            input: if value["input"].is_null() { json!({}) } else { value["input"].clone() },
        },
        "tool_result" => result(value),
        "thinking" => Block::Thinking {
            text: text(value, "text"),
            payload: Some(value["payload"].clone()).filter(|payload| !payload.is_null()),
            origin: origin(value),
        },
        "native" => Block::Native { origin: origin(value)?, item: value["item"].clone() },
        _ => return None,
    })
}

fn message(message: &Message) -> Value {
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    json!({ "role": role, "blocks": message.blocks.iter().map(sent).collect::<Vec<_>>() })
}

pub fn bare<'a>(provider: &str, model: &'a str) -> &'a str {
    model.strip_prefix(provider).and_then(|rest| rest.strip_prefix(':')).unwrap_or(model)
}

pub fn turn(provider: &str, request: &TurnRequest, conversation: uuid::Uuid, kept: Option<(&Value, usize)>) -> Value {
    let tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| json!({ "name": tool.name, "description": tool.description, "schema": tool.schema }))
        .collect();
    json!({
        "model": bare(provider, &request.model),
        "system": request.system,
        "messages": request.messages.iter().map(message).collect::<Vec<_>>(),
        "tools": tools,
        "effort": request.effort.cli_value(),
        "max_tokens": request.max_tokens,
        "intent": { "cache": request.intent.cache, "priority": request.intent.priority, "key": conversation.to_string() },
        "conversation": conversation.to_string(),
        "kept": kept.map_or(Value::Null, |(value, sent)| json!({ "value": value, "sent": sent })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_goes_out_and_comes_back_as_it_was() {
        let shown = domain::Image { media_type: "image/png".into(), data: "AA==".into() };
        let blocks = [
            Block::Text("hi".into()),
            Block::Image(shown.clone()),
            Block::ToolUse { id: "t".into(), name: "Read".into(), input: json!({"a": 1}) },
            Block::ToolResult { id: "t".into(), content: "x".into(), is_error: true },
            Block::ToolResultRich { id: "t".into(), content: "x".into(), images: vec![shown], is_error: false },
            Block::Thinking { text: "hm".into(), payload: Some(json!("sig")), origin: Some(ReasoningOrigin::of("o")) },
            Block::Thinking { text: "plain".into(), payload: None, origin: None },
            Block::Native { origin: ReasoningOrigin::of("o"), item: json!({"k": true}) },
        ];
        for block in blocks {
            assert_eq!(received(&sent(&block)).as_ref(), Some(&block));
        }
    }

    #[test]
    fn a_reminder_goes_out_as_the_host_wraps_it() {
        let sent = sent(&Block::Reminder("be brief".into()));
        assert_eq!(sent["type"], "reminder");
        assert_eq!(sent["text"], "<system-reminder>\nbe brief\n</system-reminder>");
    }

    #[test]
    fn a_stored_reasoning_signature_reads_as_its_payload() {
        let stored = json!({"Thinking": {"text": "t", "signature": "s", "origin": "o"}});
        let block: Block = serde_json::from_value(stored).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            block,
            Block::Thinking { text: "t".into(), payload: Some(json!("s")), origin: Some(ReasoningOrigin::of("o")) }
        );
    }

    #[test]
    fn the_model_goes_out_without_the_provider_prefix() {
        assert_eq!(bare("acme", "acme:large-1"), "large-1");
        assert_eq!(bare("acme", "other:large-1"), "other:large-1");
        assert_eq!(bare("acme", "large-1"), "large-1");
    }
}
