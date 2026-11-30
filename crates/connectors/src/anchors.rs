use std::cmp::Ordering;
use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::EventSpec;
use crate::descriptor::ActionSpec;

const ARGS: &str = "/args/";
const RESULT: &str = "/result";
const DATA: &str = "/data/";
const ENVELOPE: [&str; 2] = ["/subject", "/scope"];
const AT: &str = "/at";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub action: String,
    pub same: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub event: String,
    pub read: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ties: Vec<Tie>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tie {
    pub event: String,
    pub read: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    same: Vec<(String, Value)>,
    version: Option<Seen>,
}

#[derive(Debug, Clone, PartialEq)]
struct Seen {
    version: Version,
    value: Value,
    ties: Vec<Value>,
}

impl Seen {
    fn order(&self, event: &Value) -> Option<Ordering> {
        let first = compared(event.pointer(&self.version.event)?, &self.value)?;
        let ties = self.version.ties.iter().zip(&self.ties);
        let broken = || ties.filter_map(|(tie, read)| tie.order(event, read)).find(|order| order.is_ne());
        Some(if first.is_eq() { broken().unwrap_or(first) } else { first })
    }
}

impl Tie {
    fn order(&self, event: &Value, read: &Value) -> Option<Ordering> {
        let event = event.pointer(&self.event)?;
        if self.order.is_empty() {
            return compared(event, read);
        }
        let rank = |value: &Value| {
            let holds = |step: &Value| step == value || step.as_array().is_some_and(|all| all.contains(value));
            self.order.iter().position(holds)
        };
        Some(rank(event)?.cmp(&rank(read)?))
    }
}

fn filled(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| !value.is_null() && value.as_str() != Some("")).cloned()
}

fn instant(value: &Value) -> Option<Timestamp> {
    value.as_str()?.trim().parse().ok()
}

fn compared(event: &Value, read: &Value) -> Option<Ordering> {
    if let (Some(event), Some(read)) = (event.as_f64(), read.as_f64()) {
        return event.partial_cmp(&read);
    }
    Some(instant(event)?.cmp(&instant(read)?))
}

impl Anchor {
    pub fn shown(&self, args: &Value, result: &Value) -> Vec<Shown> {
        let Some(each) = &self.each else { return self.one(args, result).into_iter().collect() };
        let whole = json!({ "result": result });
        let listed = whole.pointer(each).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        listed.iter().filter_map(|found| self.one(args, found)).collect()
    }

    fn one(&self, args: &Value, result: &Value) -> Option<Shown> {
        let place = json!({ "args": args, "result": result });
        let same = self
            .same
            .iter()
            .map(|(event, read)| Some((event.clone(), filled(place.pointer(read))?)))
            .collect::<Option<Vec<_>>>()?;
        let read = |path: &str| filled(place.pointer(path)).unwrap_or(Value::Null);
        let seen = |version: &Version| Seen {
            version: version.clone(),
            value: read(&version.read),
            ties: version.ties.iter().map(|tie| read(&tie.read)).collect(),
        };
        Some(Shown { same, version: self.version.as_ref().map(seen) })
    }

    fn ties(&self) -> impl Iterator<Item = &Tie> {
        self.version.iter().flat_map(|version| &version.ties)
    }

    fn ordered(&self) -> impl Iterator<Item = &str> {
        let versions = self.version.iter().map(|version| &version.event);
        versions.chain(self.ties().map(|tie| &tie.event)).map(String::as_str)
    }

    fn event_paths(&self) -> impl Iterator<Item = &str> {
        self.same.keys().map(String::as_str).chain(self.ordered())
    }

    fn read_paths(&self) -> impl Iterator<Item = &str> {
        let versions = self.version.iter().map(|version| &version.read);
        self.same.values().chain(versions).chain(self.ties().map(|tie| &tie.read)).map(String::as_str)
    }

    pub(crate) fn checked(&self, fields: &[&str]) -> Result<(), String> {
        if self.same.is_empty() {
            return Err(format!("after {} says nothing in common with the event (same)", self.action));
        }
        let known = |path: &&str| {
            ENVELOPE.contains(path) || path.strip_prefix(DATA).is_some_and(|rest| fields.contains(&head(rest)))
        };
        let same = self.same.keys().map(String::as_str).find(|path| !known(path));
        if let Some(path) = same.or_else(|| self.ordered().find(|path| *path != AT && !known(path))) {
            return Err(format!("after {} looks at {path}, which the event does not declare", self.action));
        }
        let reads = |path: &&str| path.starts_with(ARGS) || within_result(path);
        if let Some(path) = self.read_paths().find(|path| !reads(path)) {
            return Err(format!("after {} reads {path}, expected {ARGS}… or {RESULT}…", self.action));
        }
        match self.each.as_deref().filter(|each| !within_result(each)) {
            Some(each) => Err(format!("after {} lists {each}, expected {RESULT}…", self.action)),
            None => Ok(()),
        }
    }
}

fn within_result(path: &str) -> bool {
    path.strip_prefix(RESULT).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn head(path: &str) -> &str {
    path.split('/').next().unwrap_or_default()
}

impl Shown {
    pub fn is_about(&self, event: &Value) -> bool {
        self.same.iter().all(|(path, value)| event.pointer(path) == Some(value))
    }

    fn order(&self, event: &Value) -> Option<Ordering> {
        self.version.as_ref()?.order(event)
    }

    pub fn versioned(&self) -> bool {
        self.version.is_some()
    }

    pub fn precedes(&self, event: &Value) -> bool {
        self.order(event) == Some(Ordering::Greater)
    }

    pub fn outdates(&self, event: &Value) -> bool {
        self.is_about(event) && self.order(event) == Some(Ordering::Less)
    }
}

fn schema_at<'a>(schema: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('/').filter(|part| !part.is_empty()).try_fold(schema, |schema, part| schema["properties"].get(part))
}

fn lacks(schema: &Value, field: &str) -> bool {
    !field.is_empty() && schema["properties"].as_object().is_some_and(|fields| !fields.contains_key(field))
}

fn unread(anchor: &Anchor, action: &ActionSpec) -> Vec<String> {
    let mut found = Vec::new();
    let mut result = Some(&action.output_schema);
    if let Some(each) = &anchor.each {
        let listed = schema_at(&action.output_schema, each.trim_start_matches(RESULT));
        if listed.is_some_and(|listed| listed["type"].is_string() && listed["type"] != "array") {
            found.push(format!("lists {each} of {}, which is not a list", action.name));
        }
        result = listed.map(|listed| &listed["items"]);
    }
    for path in anchor.read_paths() {
        let (schema, field) = match path.strip_prefix(ARGS) {
            Some(rest) => (Some(&action.input_schema), head(rest)),
            None => (result, head(path.trim_start_matches(RESULT).trim_start_matches('/'))),
        };
        if schema.is_some_and(|schema| lacks(schema, field)) {
            found.push(format!("reads {path}, which {} does not declare", action.name));
        }
    }
    found
}

fn dated(value: &Value) -> Vec<&str> {
    let fields = value.as_object().into_iter().flatten();
    fields.filter(|(_, value)| instant(value).is_some()).map(|(name, _)| name.as_str()).collect()
}

fn versions(anchor: &Anchor, action: &ActionSpec, sample: Option<&Value>, answers: &[Value]) -> Vec<String> {
    let items = |answer: &Value| match &anchor.each {
        Some(each) => json!({ "result": answer }).pointer(each).and_then(Value::as_array).cloned().unwrap_or_default(),
        None => vec![answer.clone()],
    };
    let shown: Vec<Value> = answers.iter().flat_map(items).collect();
    let mut found: Vec<String> = shown.iter().flat_map(dated).map(str::to_owned).collect();
    let listed = anchor.each.as_deref().map(|each| each.trim_start_matches(RESULT));
    let declared = match listed {
        Some(path) => schema_at(&action.output_schema, path).map(|schema| &schema["items"]["properties"]),
        None => Some(&action.output_schema["properties"]),
    };
    let both = sample.map(dated).unwrap_or_default();
    found.extend(both.into_iter().filter(|name| declared.is_some_and(|fields| fields[name].is_object())).map(str::to_owned));
    found.sort();
    found.dedup();
    found
}

fn unversioned(anchor: &Anchor, action: &ActionSpec, sample: Option<&Value>, answers: &[Value]) -> Option<String> {
    if anchor.version.is_some() {
        return None;
    }
    let carried = versions(anchor, action, sample, answers).join(", ");
    (!carried.is_empty()).then(|| format!("has no version, and {} carries one ({carried})", action.name))
}

pub fn problems(
    spec: &EventSpec,
    actions: &[ActionSpec],
    sample: Option<&Value>,
    answers: &dyn Fn(&str) -> Vec<Value>,
) -> Vec<String> {
    let mut found = Vec::new();
    for anchor in &spec.after {
        let shown = format!("the event {} comes after {}", spec.name, anchor.action);
        match actions.iter().find(|action| action.name == anchor.action) {
            None => found.push(format!("{shown}, which the connector does not offer")),
            Some(action) => {
                let bare = unversioned(anchor, action, sample, &answers(&action.name));
                found.extend(unread(anchor, action).into_iter().chain(bare).map(|why| format!("{shown} but {why}")));
            }
        }
        let Some(sample) = sample else { continue };
        let whole = json!({ "data": sample });
        let missing = anchor.event_paths().filter(|path| path.starts_with(DATA) && whole.pointer(path).is_none());
        found.extend(missing.map(|path| format!("{shown} but its sample lacks {path}")));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(declared: Value) -> Anchor {
        serde_json::from_value(declared).expect("anchor")
    }

    fn ran() -> Anchor {
        anchor(json!({
            "action": "line.run", "same": { "/subject": "/result/ref" },
            "version": { "event": "/data/updated", "read": "/result/updated" }
        }))
    }

    fn event(subject: &str, updated: &str) -> Value {
        json!({ "subject": subject, "data": { "updated": updated } })
    }

    #[test]
    fn a_read_speaks_only_of_its_resource_and_only_what_is_newer_comes_after_it() {
        let read = json!({ "ref": "r1", "updated": "2026-01-01T10:00:00Z" });
        let shown = ran().shown(&Value::Null, &read).remove(0);
        let newer = event("r1", "2026-01-01T07:00:01-03:00");
        let older = event("r1", "2026-01-01T09:59:59Z");
        assert!(shown.is_about(&newer) && shown.precedes(&newer) && !shown.outdates(&newer));
        assert!(!shown.precedes(&older) && shown.outdates(&older));
        let same = event("r1", "2026-01-01T10:00:00Z");
        assert!(!shown.precedes(&same) && !shown.outdates(&same));
        assert!(!shown.is_about(&event("r2", "2026-01-01T10:00:01Z")));
        let unread = event("r1", "soon");
        assert!(!shown.precedes(&unread) && !shown.outdates(&unread));
        let unversioned = ran().shown(&Value::Null, &json!({ "ref": "r1" })).remove(0);
        assert!(!unversioned.precedes(&newer) && !unversioned.outdates(&older), "a read with no version opens nothing");
    }

    #[test]
    fn a_list_anchors_each_resource_it_shows_and_the_arguments_anchor_too() {
        let listed = anchor(json!({
            "action": "line.runs", "each": "/result/runs", "same": { "/data/run": "/result/id", "/scope": "/args/repo" }
        }));
        let shown = listed.shown(&json!({ "repo": "o/r" }), &json!({ "runs": [{ "id": 1 }, { "id": 2 }, {}] }));
        assert_eq!(shown.len(), 2);
        let about = json!({ "scope": "o/r", "data": { "run": 2 } });
        assert!(!shown[0].is_about(&about) && shown[1].is_about(&about));
        assert!(!shown[1].versioned() && !shown[1].precedes(&about), "without a version nothing is known to be newer");
        assert!(!shown[1].is_about(&json!({ "scope": "o/x", "data": { "run": 2 } })));
    }

    fn tied() -> Shown {
        let line = anchor(json!({
            "action": "line.run", "same": { "/subject": "/result/ref" },
            "version": { "event": "/data/updated", "read": "/result/updated", "ties": [
                { "event": "/data/attempt", "read": "/result/attempt" },
                { "event": "/data/state", "read": "/result/state", "order": ["queued", ["running", "waiting"], ["passed", "failed"]] },
            ] },
        }));
        let read = json!({ "ref": "r1", "updated": "2026-01-01T10:00:00Z", "attempt": 2, "state": "running" });
        line.shown(&Value::Null, &read).remove(0)
    }

    #[test]
    fn a_tie_is_broken_by_what_the_connector_orders_and_never_by_a_mere_difference() {
        let at = |attempt: u32, state: &str, updated: &str| {
            json!({ "subject": "r1", "data": { "updated": updated, "attempt": attempt, "state": state } })
        };
        const SAME: &str = "2026-01-01T10:00:00Z";
        let shown = tied();
        assert!(shown.precedes(&at(2, "passed", SAME)), "it finished in the second it was read in");
        assert!(!shown.precedes(&at(2, "running", SAME)) && !shown.outdates(&at(2, "running", SAME)));
        assert!(!shown.precedes(&at(2, "waiting", SAME)) && !shown.outdates(&at(2, "waiting", SAME)));
        assert!(shown.outdates(&at(2, "queued", SAME)));
        assert!(shown.outdates(&at(1, "passed", SAME)), "the attempt before it is older");
        assert!(shown.precedes(&at(3, "queued", SAME)));
        assert!(!shown.precedes(&at(2, "unknown", SAME)) && !shown.outdates(&at(2, "unknown", SAME)));
        assert!(shown.outdates(&at(3, "passed", "2026-01-01T09:59:59Z")), "the tie never beats the version");
    }

    #[test]
    fn the_time_of_an_event_is_a_version_but_not_what_two_things_have_in_common() {
        let at = json!({ "action": "a.b", "same": { "/subject": "/result" }, "version": { "event": "/at", "read": "/result/updated" } });
        assert!(anchor(at).checked(&[]).is_ok());
        let same = json!({ "action": "a.b", "same": { "/at": "/result/at" } });
        assert!(anchor(same).checked(&[]).is_err());
        let tie = json!({ "action": "a.b", "same": { "/subject": "/result" }, "version": { "event": "/at", "read": "/result/u", "ties": [{ "event": "/data/x", "read": "/result/x" }] } });
        assert!(anchor(tie).checked(&[]).is_err_and(|why| why.contains("/data/x")));
    }

    #[test]
    fn a_wrong_anchor_says_what_is_wrong() {
        let wrong = |declared: Value| anchor(declared).checked(&["run"]).expect_err("refused");
        assert!(wrong(json!({ "action": "line.run", "same": {} })).contains("nothing in common"));
        assert!(wrong(json!({ "action": "a.b", "same": { "/data/x": "/result/x" } })).contains("does not declare"));
        assert!(wrong(json!({ "action": "a.b", "same": { "/data/run": "ref" } })).contains("reads ref"));
        let listed = json!({ "action": "a.b", "each": "/args", "same": { "/data/run": "/result" } });
        assert!(wrong(listed).contains("lists /args"));
        assert!(serde_json::from_value::<Anchor>(json!({ "action": "a.b", "same": {}, "window": "1h" })).is_err());
        assert!(anchor(json!({ "action": "a.b", "same": { "/data/run": "/result/ref" } })).checked(&["run"]).is_ok());
    }
}
