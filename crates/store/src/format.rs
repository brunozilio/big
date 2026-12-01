use serde::Serialize;
use serde::de::Error as _;
use serde_json::{Value, json};

pub(crate) const FORMAT: u64 = 1;
const UNMARKED: u64 = 1;
const FIELD: &str = "format";

pub(crate) fn marked(kept: &impl Serialize) -> serde_json::Result<String> {
    let mut value = serde_json::to_value(kept)?;
    if let Some(fields) = value.as_object_mut() {
        fields.insert(FIELD.to_owned(), json!(FORMAT));
    }
    serde_json::to_string(&value)
}

pub(crate) fn unmarked(value: &mut Value) -> u64 {
    let mark = value.as_object_mut().and_then(|fields| fields.remove(FIELD));
    mark.and_then(|mark| mark.as_u64()).unwrap_or(UNMARKED)
}

pub(crate) fn of(text: &str) -> u64 {
    serde_json::from_str::<Value>(text).map_or(UNMARKED, |mut value| unmarked(&mut value))
}

fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(all) => all.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

fn kept_whole(written: &Value, understood: &Value) -> bool {
    match (written, understood) {
        (Value::Object(fields), _) => fields.iter().all(|(name, field)| match understood.get(name) {
            Some(known) => kept_whole(field, known),
            None => empty(field),
        }),
        (Value::Array(all), Value::Array(known)) => {
            all.len() == known.len() && all.iter().zip(known).all(|(one, other)| kept_whole(one, other))
        }
        (Value::String(_) | Value::Bool(_), _) => written == understood,
        _ => true,
    }
}

pub(crate) fn newer() -> serde_json::Error {
    serde_json::Error::custom("it was written by a newer version and this one does not know all of it")
}

pub(crate) fn older() -> serde_json::Error {
    serde_json::Error::custom("it was written by an older version")
}

pub(crate) fn whole(mark: u64, written: &Value, understood: &impl Serialize) -> serde_json::Result<()> {
    if mark <= FORMAT || kept_whole(written, &serde_json::to_value(understood)?) { Ok(()) } else { Err(newer()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPES: [&str; 3] = [
        include_str!("../../domain/src/workflow/event.rs"),
        include_str!("../../domain/src/workflow/item.rs"),
        include_str!("../../domain/src/workflow/reduce.rs"),
    ];

    const SEEN: [u64; 3] = [0xe2f6_26a4_b20c_0917, 0x5d51_ca78_409c_5013, 0x150c_a5cf_8b2e_90a8];

    #[test]
    fn the_format_grows_with_what_an_item_says() {
        let now = SHAPES.map(database::fingerprint);
        assert_eq!(
            now, SEEN,
            "raise FORMAT when a field, a variant or what an event does to an item is new; then note the new {now:#x?}"
        );
    }

    #[test]
    fn what_this_version_would_drop_is_seen_at_any_depth() {
        let known = json!({ "a": { "b": [{ "c": 1 }] }, "state": "done" });
        assert!(kept_whole(&json!({ "a": { "b": [{ "c": 1, "more": [] }] }, "state": "done", "x": null }), &known));
        for written in [
            json!({ "a": { "b": [{ "c": 1, "more": 2 }] } }),
            json!({ "more": true }),
            json!({ "a": { "b": [{ "c": 1 }, {}] } }),
            json!({ "state": "paused" }),
        ] {
            assert!(!kept_whole(&written, &known), "{written}");
        }
    }
}
