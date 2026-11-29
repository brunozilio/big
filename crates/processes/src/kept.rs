use std::collections::BTreeMap;

use serde_json::Value;

use super::launch::Keep;

struct Entry {
    params: Value,
    told: u64,
}

pub(crate) struct Kept {
    rules: Vec<Keep>,
    of: BTreeMap<String, BTreeMap<String, Entry>>,
    told: u64,
}

pub fn at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    if path.is_empty() {
        return Some(value);
    }
    path.split('.').try_fold(value, |inside, key| match inside {
        Value::Object(fields) => fields.get(key),
        Value::Array(items) => key.parse::<usize>().ok().and_then(|index| items.get(index)),
        _ => None,
    })
}

fn named(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Kept {
    pub(crate) fn new(rules: Vec<Keep>) -> Self {
        Self { rules, of: BTreeMap::new(), told: 0 }
    }

    pub(crate) fn keep(&mut self, method: &str, params: &Value) -> bool {
        let Some(rule) = self.rules.iter().find(|rule| rule.method == method) else { return false };
        let Some(by) = at(params, &rule.by).map(named) else { return false };
        let most = rule.most.max(1);
        self.told += 1;
        let entries = self.of.entry(method.to_owned()).or_default();
        entries.insert(by, Entry { params: params.clone(), told: self.told });
        while entries.len() > most {
            let Some(oldest) = entries.iter().min_by_key(|(_, entry)| entry.told).map(|(by, _)| by.clone()) else {
                break;
            };
            entries.remove(&oldest);
        }
        true
    }

    pub(crate) fn find(&self, method: &str, fits: impl Fn(&Value) -> bool) -> Option<Value> {
        self.of.get(method)?.values().map(|entry| &entry.params).find(|params| fits(params)).cloned()
    }

    pub(crate) fn all(&self, method: &str) -> Vec<Value> {
        self.of
            .get(method)
            .map(|entries| entries.values().map(|entry| entry.params.clone()).collect())
            .unwrap_or_default()
    }

    pub(crate) fn forget(&mut self, method: &str, by: &Value) {
        if let Some(entries) = self.of.get_mut(method) {
            entries.remove(&named(by));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kept(most: usize) -> Kept {
        Kept::new(vec![Keep { method: "said".into(), by: "where.uri".into(), most }])
    }

    #[test]
    fn the_last_notification_is_kept_per_value_of_its_field_and_the_oldest_go_first() {
        let mut kept = kept(2);
        assert!(!kept.keep("other", &json!({ "where": { "uri": "a" } })));
        assert!(!kept.keep("said", &json!({ "nowhere": 1 })));
        for (uri, n) in [("a", 1), ("b", 2), ("a", 3), ("c", 4)] {
            assert!(kept.keep("said", &json!({ "where": { "uri": uri }, "n": n })));
        }
        let all: Vec<i64> = kept.all("said").iter().filter_map(|params| params["n"].as_i64()).collect();
        assert_eq!(all, [3, 4], "b was the oldest");
        assert_eq!(kept.find("said", |params| params["n"] == 3), Some(json!({ "where": { "uri": "a" }, "n": 3 })));
        kept.forget("said", &json!("a"));
        assert_eq!(kept.all("said").len(), 1);
        assert!(kept.all("other").is_empty());
    }

    #[test]
    fn a_path_walks_objects_and_lists() {
        let value = json!({ "a": { "b": [10, { "c": true }] } });
        assert_eq!(at(&value, "a.b.1.c"), Some(&json!(true)));
        assert_eq!(at(&value, "a.b.0"), Some(&json!(10)));
        assert_eq!(at(&value, "a.x"), None);
        assert_eq!(at(&value, ""), Some(&value));
    }
}
