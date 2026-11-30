use domain::workflow::WorkItem;
use serde::Deserialize;
use serde_json::Value;

const FILE: (&str, &str) = (content::declarations::ITEM_TRAIL, "TRAIL");

#[derive(Debug, Deserialize)]
struct Shown {
    block: String,
    field: String,
}

impl Shown {
    fn of(&self, block: &Value) -> Option<Value> {
        let value = block.get(&self.field).filter(|value| !value.is_null() && block["type"] == self.block.as_str())?;
        Some(value.clone())
    }
}

fn declared() -> Vec<Shown> {
    let found = content::value(FILE.0, FILE.1).unwrap_or_default();
    let listed = found.as_array().map(Vec::as_slice).unwrap_or_default();
    listed.iter().filter_map(|shown| serde_json::from_value(shown.clone()).ok()).collect()
}

pub fn of(item: &WorkItem) -> Value {
    let shown = declared();
    let of_block = |block: &Value| shown.iter().find_map(|shown| shown.of(block));
    let found = item.steps.iter().rev().find_map(|run| run.view.as_array()?.iter().find_map(of_block));
    found.unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_block_the_content_declares_becomes_the_trail() {
        assert!(declared().is_empty(), "the platform declares no block of its own");
        let shown = Shown { block: "lanes".into(), field: "list".into() };
        assert_eq!(shown.of(&json!({ "type": "lanes", "list": [1] })), Some(json!([1])));
        assert_eq!(shown.of(&json!({ "type": "lanes" })), None);
        assert_eq!(shown.of(&json!({ "type": "other", "list": [1] })), None);
    }
}
