use std::collections::BTreeMap;

use serde_json::Value;

use super::fixture::FILE;
use crate::catalog::EventSpec;
use crate::descriptor::ActionSpec;

fn sample_problems(spec: &EventSpec, sample: &Value) -> Vec<String> {
    let shown = &spec.name;
    let validator = match jsonschema::validator_for(&spec.schema) {
        Ok(validator) => validator,
        Err(error) => return vec![format!("the event {shown} declares a schema that does not read: {error}")],
    };
    let mut found: Vec<String> = validator
        .iter_errors(sample)
        .map(|error| format!("the sample of {shown} does not fit its schema at {}: {error}", error.instance_path))
        .collect();
    for filter in spec.filters.iter().filter(|filter| sample.get(filter.as_str()).is_none()) {
        found.push(format!("the sample of {shown} lacks {filter}, which the event filters by"));
    }
    found
}

pub fn checked(catalog: &[EventSpec], samples: &BTreeMap<String, Value>, polls: bool) -> Vec<String> {
    let mut found = Vec::new();
    if polls && catalog.is_empty() {
        found.push("polls but declares no events(): say which events it emits".to_owned());
    }
    for spec in catalog {
        match samples.get(&spec.name) {
            Some(sample) => found.extend(sample_problems(spec, sample)),
            None => found.push(format!("the event {} has no sample in {FILE} (events)", spec.name)),
        }
    }
    for name in samples.keys().filter(|name| !catalog.iter().any(|spec| &spec.name == *name)) {
        found.push(format!("{FILE} samples the event {name}, which the connector does not declare"));
    }
    found
}

pub fn anchored(catalog: &[EventSpec], actions: &[ActionSpec], samples: &BTreeMap<String, Value>) -> Vec<String> {
    catalog.iter().flat_map(|spec| crate::anchors::problems(spec, actions, samples.get(&spec.name))).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec() -> EventSpec {
        let declared = json!([{
            "name": "acme.ticket.opened",
            "capability": "desk",
            "schema": { "type": "object", "required": ["title"], "properties": { "title": { "type": "string" }, "kind": { "type": "string" } } },
            "filters": ["kind"]
        }]);
        crate::catalog::read("acme", &declared).expect("reads").remove(0)
    }

    #[test]
    fn an_anchor_names_an_action_and_fields_that_exist() {
        let looked = {
            use domain::operation::{Kind, Profile, Reversible, Risk};
            Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, false, false)
        };
        let output = json!({ "type": "object", "properties": { "ref": {} } });
        let actions = [ActionSpec::read("desk.ticket", json!({ "properties": { "id": {} } }), output, looked)];
        let anchored_on = |after: Value| {
            let mut spec = spec();
            spec.after = serde_json::from_value(json!([after])).expect("anchor");
            let samples = BTreeMap::from([(spec.name.clone(), json!({ "title": "t" }))]);
            anchored(&[spec], &actions, &samples)
        };
        let on =
            |action: &str, event: &str, read: &str| anchored_on(json!({ "action": action, "same": { event: read } }));
        assert!(on("desk.ticket", "/subject", "/result/ref").is_empty());
        assert!(on("desk.ticket", "/subject", "/args/id").is_empty());
        assert!(on("desk.gone", "/subject", "/result/ref")[0].contains("does not offer"));
        assert!(on("desk.ticket", "/subject", "/result/key")[0].contains("does not declare"));
        assert!(on("desk.ticket", "/subject", "/args/key")[0].contains("does not declare"));
        assert!(on("desk.ticket", "/data/kind", "/args/id")[0].contains("sample lacks"));
        let listed = json!({ "action": "desk.ticket", "each": "/result", "same": { "/subject": "/result/ref" } });
        assert!(anchored_on(listed)[0].contains("is not a list"));
    }

    #[test]
    fn every_event_has_a_sample_that_fits_its_schema() {
        let good = BTreeMap::from([("acme.ticket.opened".to_owned(), json!({ "title": "t", "kind": "bug" }))]);
        assert!(checked(&[spec()], &good, true).is_empty());
        let none = checked(&[spec()], &BTreeMap::new(), true);
        assert!(none[0].contains("has no sample"), "{none:?}");
        let wrong = BTreeMap::from([("acme.ticket.opened".to_owned(), json!({ "title": 3 }))]);
        let found = checked(&[spec()], &wrong, true);
        assert!(found.iter().any(|why| why.contains("does not fit its schema")), "{found:?}");
        assert!(found.iter().any(|why| why.contains("lacks kind")), "{found:?}");
        let stray = BTreeMap::from([("acme.other".to_owned(), json!({}))]);
        assert!(checked(&[], &stray, false)[0].contains("does not declare"));
        assert!(checked(&[], &BTreeMap::new(), true)[0].contains("declares no events()"));
        assert!(checked(&[], &BTreeMap::new(), false).is_empty());
    }
}
