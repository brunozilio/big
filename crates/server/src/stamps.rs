use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use crate::marks::{iso, now_ms};

#[derive(Debug, Default)]
pub struct Stamps {
    known: Mutex<HashMap<String, (String, i64)>>,
    told: Mutex<HashMap<String, String>>,
    telling: Mutex<()>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Stamps {
    pub fn stamp(&self, mut item: Value, born: i64) -> Value {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        item["updatedAt"] = Value::Null;
        let signature = item.to_string();
        let mut known = locked(&self.known);
        let at = match known.get(&id) {
            Some((seen, at)) if *seen == signature => *at,
            Some((_, at)) => now_ms().max(at + 1),
            None => born,
        };
        known.insert(id, (signature, at));
        item["updatedAt"] = json!(iso(at));
        item
    }

    pub fn in_turn(&self) -> MutexGuard<'_, ()> {
        locked(&self.telling)
    }

    pub fn news(&self, item: &Value) -> bool {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        let now = platform::crypto::hex(&platform::crypto::sha256(item.to_string().as_bytes()));
        locked(&self.told).insert(id, now.clone()).is_none_or(|before| before != now)
    }

    pub fn forget(&self, id: &str) -> bool {
        let told = locked(&self.told).remove(id).is_some();
        locked(&self.known).remove(id).is_some() || told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_moves_only_when_the_item_changes_and_starts_where_every_server_starts_it() {
        let stamps = Stamps::default();
        let first = stamps.stamp(json!({ "id": "a", "x": 1 }), 5_000);
        assert_eq!(first["updatedAt"], iso(5_000));
        assert_eq!(stamps.stamp(json!({ "id": "a", "x": 1 }), 9_000)["updatedAt"], first["updatedAt"]);
        assert_ne!(stamps.stamp(json!({ "id": "a", "x": 2 }), 5_000)["updatedAt"], first["updatedAt"]);
        assert!(stamps.forget("a"));
    }

    #[test]
    fn what_a_listing_read_first_is_still_told_once() {
        let stamps = Stamps::default();
        assert!(stamps.news(&stamps.stamp(json!({ "id": "a", "x": 1 }), 1)));
        let listed = stamps.stamp(json!({ "id": "a", "x": 2 }), 1);
        assert!(stamps.news(&stamps.stamp(json!({ "id": "a", "x": 2 }), 1)), "the listing told nobody");
        assert!(!stamps.news(&listed));
    }
}
